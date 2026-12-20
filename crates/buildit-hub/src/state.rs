use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use buildit_core::{
    AuthProvider, BuildManifest, BuildState, CompileCacheMode, ContainerRuntime, DistroProfile,
    EnvImageRecord, InternalRepoDef, LogEntry, ProxyConfig, RepoSnapshotRecord, Role, RuntimeConfig,
    SignerFileConfig, SourcePrepOverride, SourceType,
};
use buildit_distro::load_profiles_dir;
use buildit_runtime::{DockerBuildKitRuntime, build_runtime};
use buildit_signer::{PublicKeyMeta, discover_public_keys};
use buildit_storage::{
    ArtifactStore, LocalArtifactStore, OciRegistryClient, S3ArtifactStore, oci_platform_for_arch,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast};
use uuid::Uuid;

use crate::auth::{
    ApiTokenAuthProvider, AuthChain, OidcAuthProvider, OidcConfig, TrustedHeaderAuthProvider,
    bootstrap_admin_token,
};
use crate::db::Db;
use crate::observability::MirrorRecord;
use crate::orchestration::{ChainBuildRecord, MassRebuildRecord};
use crate::repro::ReproReport;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiTokenRecord {
    pub id: Uuid,
    pub name: String,
    pub owner: String,
    pub token_prefix: String,
    #[serde(skip_serializing)]
    pub token_hash: String,
    pub roles: Vec<Role>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagRecord {
    pub id: Uuid,
    pub name: String,
    pub distro_profile_id: String,
    pub parent_tags: Vec<String>,
    pub locked: bool,
    pub description: String,
    #[serde(default)]
    pub is_side_tag: bool,
    #[serde(default)]
    pub base_tag: Option<String>,
    #[serde(default)]
    pub merged_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetRecord {
    pub id: Uuid,
    pub name: String,
    pub distro_profile_id: String,
    pub build_tag: String,
    pub dest_tag: String,
    pub enabled_arches: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerRecord {
    pub id: Uuid,
    pub name: String,
    pub arch: String,
    pub runtime_kind: String,
    pub concurrency: u32,
    pub active_tasks: u32,
    pub status: String,
    pub last_heartbeat_at: DateTime<Utc>,
}

impl WorkerRecord {
    pub fn is_online_at(&self, now: DateTime<Utc>, stale_after_secs: i64) -> bool {
        self.status == "online"
            && (now - self.last_heartbeat_at).num_seconds() <= stale_after_secs
    }

    pub fn with_effective_status(&self, now: DateTime<Utc>, stale_after_secs: i64) -> Self {
        let mut copy = self.clone();
        if copy.status == "online" && !self.is_online_at(now, stale_after_secs) {
            copy.status = "offline".into();
        }
        copy
    }
}

fn default_artifact_kind() -> String {
    "pkg".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildArtifactDto {
    pub filename: String,
    pub arch: String,
    #[serde(default = "default_artifact_kind")]
    pub kind: String,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsigned_sha256: Option<String>,
    pub signed: bool,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinnedEnvSnapshot {
    pub base_repo_snapshot_id: String,
    pub repo_snapshot_id: String,
    #[serde(default)]
    pub internal_repos: Vec<InternalRepoDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_date_epoch: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildTaskRecord {
    pub id: Uuid,
    pub build_id: Uuid,
    pub arch: String,
    pub state: String, // "queued" | "leased" | "succeeded" | "failed" | "canceled"
    pub worker_id: Option<Uuid>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub extra_deps: Vec<String>,
    #[serde(default)]
    pub source_prep: Option<SourcePrepOverride>,
    #[serde(default)]
    pub pinned_env: Option<PinnedEnvSnapshot>,
    #[serde(default)]
    pub skip_prep: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageRecord {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub upstream_repo_url: String,
    pub default_ref: String,
    pub owner: String,
    /// Optional declarative Stage 0 source prep overrides keyed by `distro_profile_id`,
    /// `family` (`rpm`/`apk`/`custom`), or `"default"`.
    #[serde(default)]
    pub source_prep: BTreeMap<String, SourcePrepOverride>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagPackageRecord {
    pub tag_name: String,
    pub package_name: String,
    pub owner: String,
    pub blocked: bool,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildRecord {
    pub id: Uuid,
    pub package_id: Option<Uuid>,
    pub target_name: String,
    pub distro_profile_id: String,
    pub package_name: String,
    pub nvr: String,
    pub is_scratch: bool,
    pub source_type: SourceType,
    pub source_uri: String,
    pub source_ref: String,
    pub source_commit: Option<String>,
    pub arches: Vec<String>,
    pub tags: Vec<String>,
    pub state: BuildState,
    pub env_key: Option<String>,
    pub env_cache_hit: Option<bool>,
    pub base_cache_hit: Option<bool>,
    pub error_summary: Option<String>,
    pub manifest: Option<BuildManifest>,
    pub artifacts: Vec<BuildArtifactDto>,
    pub repo_index_sha256: Option<String>,
    pub base_dockerfile: Option<String>,
    pub buildroot_dockerfile: Option<String>,
    #[serde(default)]
    pub compile_cache_mode: CompileCacheMode,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookRecord {
    pub id: Uuid,
    pub name: String,
    pub provider: String,
    pub repo_url: String,
    /// Optional explicit VCS API base URL for self-hosted GitHub Enterprise / GitLab / Gitea.
    #[serde(default)]
    pub api_base_url: Option<String>,
    pub branch_pattern: String,
    pub target_name: String,
    #[serde(skip_serializing)]
    pub secret: String,
    #[serde(skip_serializing, default)]
    pub status_token: Option<String>,
    pub scratch_on_pr: bool,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub id: u64,
    pub actor: String,
    pub action: String,
    pub resource_type: String,
    pub resource_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileDto {
    pub id: String,
    pub raw_yaml: String,
    pub version: String,
    pub family: buildit_core::DistroFamily,
    pub display_name: String,
    pub arches: Vec<String>,
    pub buildroot: buildit_core::BuildrootConfig,
    pub repositories: Vec<buildit_core::RepositoryDef>,
    #[serde(skip)]
    pub profile: DistroProfile,
}

impl ProfileDto {
    pub fn from_profile(raw_yaml: String, profile: DistroProfile) -> Self {
        Self {
            id: profile.profile_key(),
            raw_yaml,
            version: profile.version.clone(),
            family: profile.family,
            display_name: profile.display_name.clone(),
            arches: profile.arches.clone(),
            buildroot: profile.buildroot.clone(),
            repositories: profile.repositories.clone(),
            profile,
        }
    }
}

#[derive(Clone)]
pub struct S3StoreSettings {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
}

#[derive(Clone)]
pub struct HubConfig {
    pub registry: String,
    pub registry_insecure: bool,
    pub data_dir: PathBuf,
    pub signer: SignerFileConfig,
    pub runtime: RuntimeConfig,
    pub public_base_url: Option<String>,
    pub internal_repo_base_url: String,
    pub task_lease_secs: u64,
    pub worker_stale_after_secs: i64,
    pub auth_required: bool,
    /// When true, submitted builds stay queued for real `buildit-worker` agents.
    pub real_workers: bool,
    pub s3: Option<S3StoreSettings>,
    pub oidc: Option<OidcConfig>,
    pub sso_user_header: Option<String>,
    pub sso_groups_header: String,
    pub proxy: ProxyConfig,
}

/// Build an outbound `reqwest::Client` honoring `ProxyConfig` (`all_proxy`,
/// `http_proxy`, `https_proxy`, `no_proxy`) for external repo metadata probes
/// and webhook callbacks.
pub fn build_outbound_http_client(
    proxy: &ProxyConfig,
    timeout: std::time::Duration,
    user_agent: &str,
) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(timeout);
    if proxy.is_configured() {
        let no_proxy = reqwest::NoProxy::from_string(&proxy.effective_no_proxy(&[]));
        if let Some(http_url) = proxy.effective_http_proxy()
            && let Ok(p) = reqwest::Proxy::http(http_url)
        {
            builder = builder.proxy(p.no_proxy(no_proxy.clone()));
        }
        if let Some(https_url) = proxy.effective_https_proxy()
            && let Ok(p) = reqwest::Proxy::https(https_url)
        {
            builder = builder.proxy(p.no_proxy(no_proxy));
        }
    }
    builder.build().unwrap_or_default()
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: HubConfig,
    pub runtime: Arc<dyn ContainerRuntime>,
    pub oci: OciRegistryClient,
    pub db: Option<Db>,
    pub auth: Arc<AuthChain>,
    pub store: Arc<dyn ArtifactStore>,
    pub tokens: Arc<RwLock<Vec<ApiTokenRecord>>>,
    pub profiles: Arc<RwLock<Vec<ProfileDto>>>,
    pub tags: Arc<RwLock<Vec<TagRecord>>>,
    pub targets: Arc<RwLock<Vec<TargetRecord>>>,
    pub packages: Arc<RwLock<Vec<PackageRecord>>>,
    pub tag_packages: Arc<RwLock<Vec<TagPackageRecord>>>,
    pub builds: Arc<RwLock<Vec<BuildRecord>>>,
    pub tasks: Arc<RwLock<Vec<BuildTaskRecord>>>,
    pub env_images: Arc<RwLock<Vec<EnvImageRecord>>>,
    pub repo_snapshots: Arc<RwLock<Vec<RepoSnapshotRecord>>>,
    pub workers: Arc<RwLock<Vec<WorkerRecord>>>,
    pub keys: Arc<RwLock<Vec<PublicKeyMeta>>>,
    pub webhooks: Arc<RwLock<Vec<WebhookRecord>>>,
    pub audit_logs: Arc<RwLock<Vec<AuditLogEntry>>>,
    pub repro_reports: Arc<RwLock<Vec<ReproReport>>>,
    /// Maps verification rebuild_id -> original build_id.
    pub pending_repro_checks: Arc<RwLock<HashMap<Uuid, Uuid>>>,
    pub chain_builds: Arc<RwLock<Vec<ChainBuildRecord>>>,
    pub mass_rebuilds: Arc<RwLock<Vec<MassRebuildRecord>>>,
    pub mirrors: Arc<RwLock<Vec<MirrorRecord>>>,
    pub logs: Arc<RwLock<HashMap<Uuid, Vec<LogEntry>>>>,
    pub log_channels: Arc<RwLock<HashMap<Uuid, broadcast::Sender<LogEntry>>>>,
}

impl AppState {
    fn build_artifact_store(cfg: &HubConfig) -> Arc<dyn ArtifactStore> {
        if let Some(s3) = &cfg.s3 {
            Arc::new(S3ArtifactStore::new(
                &s3.endpoint,
                &s3.bucket,
                &s3.region,
                &s3.access_key,
                &s3.secret_key,
            ))
        } else {
            Arc::new(LocalArtifactStore::new(cfg.data_dir.clone()))
        }
    }

    pub async fn ensure_storage_ready(&self) {
        if let Some(s3) = &self.cfg.s3 {
            let client = S3ArtifactStore::new(
                &s3.endpoint,
                &s3.bucket,
                &s3.region,
                &s3.access_key,
                &s3.secret_key,
            );
            if let Err(e) = client.ensure_bucket().await {
                tracing::warn!(error = %e, bucket = %s3.bucket, "failed to ensure S3 bucket");
            }
        }
    }

    /// Sync loaded YAML profiles into PostgreSQL and hydrate all persisted state
    /// so restarting `buildit-hub` preserves entities without hardwired seed data.
    pub async fn hydrate_from_db(&self) {
        let Some(db) = &self.db else {
            return;
        };

        // 1. Sync declarative profiles loaded from `profiles_dir`.
        for p in self.profiles.read().await.iter() {
            let _ = db.upsert_profile(&p.id, &p.profile, &p.raw_yaml).await;
        }

        // 2. Hydrate in-memory state from PostgreSQL.
        if let Ok(rows) = db.load_profiles().await
            && !rows.is_empty()
        {
            *self.profiles.write().await = rows;
        }
        if let Ok(rows) = db.load_tags().await {
            *self.tags.write().await = rows;
        }
        if let Ok(rows) = db.load_targets().await {
            *self.targets.write().await = rows;
        }
        if let Ok(rows) = db.load_packages().await {
            *self.packages.write().await = rows;
        }
        if let Ok(rows) = db.load_tag_packages().await {
            *self.tag_packages.write().await = rows;
        }
        if let Ok(mut rows) = db.load_env_images().await {
            for img in &mut rows {
                let before = img.installed_packages.len();
                buildit_core::InstalledPackage::deduplicate(&mut img.installed_packages);
                if img.installed_packages.len() != before {
                    let _ = db.upsert_env_image(img).await;
                }
            }
            *self.env_images.write().await = rows;
        }
        if let Ok(rows) = db.load_repo_snapshots().await {
            *self.repo_snapshots.write().await = rows;
        }
        if let Ok(mut rows) = db.load_builds().await {
            for b in &mut rows {
                if let Some(m) = &mut b.manifest {
                    let before_br = m.installed_packages.len();
                    let before_base = m.base_installed_packages.len();
                    buildit_core::InstalledPackage::deduplicate(&mut m.installed_packages);
                    buildit_core::InstalledPackage::deduplicate(&mut m.base_installed_packages);
                    if m.installed_packages.len() != before_br
                        || m.base_installed_packages.len() != before_base
                    {
                        let _ = db.upsert_build(b).await;
                    }
                }
            }
            *self.builds.write().await = rows;
        }
        if let Ok(rows) = db.load_tasks().await {
            *self.tasks.write().await = rows;
        }
        if let Ok(rows) = db.load_workers().await {
            *self.workers.write().await = rows;
        }
        if let Ok(rows) = db.load_webhooks().await {
            *self.webhooks.write().await = rows;
        }
        if let Ok(rows) = db.load_audit_logs().await {
            *self.audit_logs.write().await = rows;
        }
        if let Ok(rows) = db.load_repro_reports().await {
            *self.repro_reports.write().await = rows;
        }
        if let Ok(rows) = db.load_chain_builds().await {
            *self.chain_builds.write().await = rows;
        }
        if let Ok(rows) = db.load_mass_rebuilds().await {
            *self.mass_rebuilds.write().await = rows;
        }
        if let Ok(rows) = db.load_mirrors().await {
            *self.mirrors.write().await = rows;
        }
    }

    pub fn bootstrap(
        profiles_dir: PathBuf,
        cfg: HubConfig,
        admin_token: String,
        db: Option<Db>,
    ) -> Self {
        let loaded_profiles = load_profiles_dir(&profiles_dir).unwrap_or_default();
        let mut profile_dtos = Vec::new();
        for p in loaded_profiles {
            let raw_yaml = serde_yaml::to_string(&p).unwrap_or_default();
            profile_dtos.push(ProfileDto::from_profile(raw_yaml, p));
        }

        let tokens = Arc::new(RwLock::new(vec![bootstrap_admin_token(&admin_token)]));
        let mut providers: Vec<Arc<dyn AuthProvider>> = vec![Arc::new(
            ApiTokenAuthProvider::new(tokens.clone()),
        )];
        if let Some(oidc_cfg) = &cfg.oidc {
            providers.push(Arc::new(OidcAuthProvider::new(oidc_cfg.clone())));
        }
        if let Some(user_hdr) = &cfg.sso_user_header {
            providers.push(Arc::new(TrustedHeaderAuthProvider {
                user_header: user_hdr.clone(),
                groups_header: cfg.sso_groups_header.clone(),
            }));
        }
        let auth = Arc::new(AuthChain::new(providers));

        let keys = discover_public_keys(&cfg.signer.public_keys_dir);
        let store: Arc<dyn ArtifactStore> = Self::build_artifact_store(&cfg);
        let oci = OciRegistryClient::new(cfg.registry_insecure);
        let runtime: Arc<dyn ContainerRuntime> = match build_runtime(&cfg.runtime) {
            Ok(rt) => Arc::from(rt),
            Err(_) => Arc::new(DockerBuildKitRuntime::default()),
        };

        Self {
            cfg,
            runtime,
            oci,
            db,
            auth,
            store,
            tokens,
            profiles: Arc::new(RwLock::new(profile_dtos)),
            tags: Arc::new(RwLock::new(vec![])),
            targets: Arc::new(RwLock::new(vec![])),
            packages: Arc::new(RwLock::new(vec![])),
            tag_packages: Arc::new(RwLock::new(vec![])),
            builds: Arc::new(RwLock::new(vec![])),
            tasks: Arc::new(RwLock::new(vec![])),
            env_images: Arc::new(RwLock::new(vec![])),
            repo_snapshots: Arc::new(RwLock::new(vec![])),
            workers: Arc::new(RwLock::new(vec![])),
            keys: Arc::new(RwLock::new(keys)),
            webhooks: Arc::new(RwLock::new(vec![])),
            audit_logs: Arc::new(RwLock::new(vec![])),
            repro_reports: Arc::new(RwLock::new(vec![])),
            pending_repro_checks: Arc::new(RwLock::new(HashMap::new())),
            chain_builds: Arc::new(RwLock::new(vec![])),
            mass_rebuilds: Arc::new(RwLock::new(vec![])),
            mirrors: Arc::new(RwLock::new(vec![])),
            logs: Arc::new(RwLock::new(HashMap::new())),
            log_channels: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn append_log(&self, build_id: Uuid, stage: &str, stream: &str, line: String) {
        self.append_task_log(build_id, None, stage, stream, line)
            .await;
    }

    pub async fn append_task_log(
        &self,
        build_id: Uuid,
        task_id: Option<Uuid>,
        stage: &str,
        stream: &str,
        line: String,
    ) {
        let now = Utc::now();
        let db_id = if let Some(db) = &self.db {
            db.insert_build_log(build_id, task_id, stage, stream, &line, now)
                .await
                .ok()
        } else {
            None
        };

        let mut logs = self.logs.write().await;
        let entries = logs.entry(build_id).or_default();
        let id = db_id.unwrap_or_else(|| {
            entries
                .last()
                .map(|e| e.id + 1)
                .unwrap_or((entries.len() as u64) + 1)
        });
        let entry = LogEntry {
            id,
            stage: stage.to_string(),
            stream: stream.to_string(),
            line,
            timestamp: now,
        };
        entries.push(entry.clone());
        drop(logs);

        let chans = self.log_channels.read().await;
        if let Some(tx) = chans.get(&build_id) {
            let _ = tx.send(entry);
        }
    }

    pub async fn load_or_get_build_logs(&self, build_id: Uuid) -> Vec<LogEntry> {
        {
            let logs = self.logs.read().await;
            if let Some(entries) = logs.get(&build_id)
                && !entries.is_empty()
            {
                return entries.clone();
            }
        }
        if let Some(db) = &self.db
            && let Ok(persisted) = db.load_build_logs(build_id).await
            && !persisted.is_empty()
        {
            let mut logs = self.logs.write().await;
            let entries = logs.entry(build_id).or_default();
            if entries.is_empty() {
                *entries = persisted.clone();
            }
            return entries.clone();
        }
        Vec::new()
    }

    pub async fn record_audit(
        &self,
        actor: &str,
        action: &str,
        resource_type: &str,
        resource_id: &str,
    ) {
        let mut audit = self.audit_logs.write().await;
        let id = (audit.len() as u64) + 1;
        audit.push(AuditLogEntry {
            id,
            actor: actor.to_string(),
            action: action.to_string(),
            resource_type: resource_type.to_string(),
            resource_id: resource_id.to_string(),
            created_at: Utc::now(),
        });
        drop(audit);

        if let Some(db) = &self.db {
            let _ = db.record_audit(actor, action, resource_type, resource_id).await;
        }
    }

    /// Backfill `env_images` entries whose `size_bytes` is still 0 by querying
    /// OCI manifest blob sizes from the registry in the background.
    pub fn spawn_env_image_size_backfill(&self) {
        let state = self.clone();
        tokio::spawn(async move {
            let missing: Vec<(String, String, String)> = state
                .env_images
                .read()
                .await
                .iter()
                .filter(|e| e.size_bytes == 0 && !e.oci_ref.is_empty())
                .map(|e| (e.env_key.clone(), e.oci_ref.clone(), e.arch.clone()))
                .collect();
            if missing.is_empty() {
                return;
            }
            let mut updated = 0usize;
            for (env_key, oci_ref, arch) in missing {
                let platform = oci_platform_for_arch(&arch);
                let sz = match state.oci.manifest_size_bytes(&oci_ref, platform).await {
                    Ok(Some(s)) if s > 0 => s,
                    Ok(_) => continue,
                    Err(e) => {
                        tracing::debug!(
                            env_key = %env_key,
                            oci_ref = %oci_ref,
                            error = %e,
                            "failed to backfill env image size from OCI registry"
                        );
                        continue;
                    }
                };
                let saved = {
                    let mut envs = state.env_images.write().await;
                    if let Some(img) = envs.iter_mut().find(|e| e.env_key == env_key)
                        && img.size_bytes == 0
                    {
                        img.size_bytes = sz;
                        Some(img.clone())
                    } else {
                        None
                    }
                };
                if let Some(rec) = saved {
                    if let Some(db) = &state.db
                        && let Err(e) = db.upsert_env_image(&rec).await
                    {
                        tracing::warn!(
                            env_key = %rec.env_key,
                            error = %e,
                            "failed to persist backfilled env_image size"
                        );
                    }
                    updated += 1;
                }
            }
            if updated > 0 {
                tracing::info!(updated, "backfilled missing env image sizes from OCI registry");
            }
        });
    }
}
