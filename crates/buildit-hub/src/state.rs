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

fn default_task_kind() -> String {
    "build".into()
}

fn default_task_method() -> String {
    "buildArch".into()
}

fn default_task_owner() -> String {
    "system".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildTaskRecord {
    pub id: Uuid,
    pub build_id: Option<Uuid>,
    #[serde(default)]
    pub parent_task_id: Option<Uuid>,
    #[serde(default = "default_task_kind")]
    pub kind: String,
    #[serde(default = "default_task_method")]
    pub method: String,
    #[serde(default = "default_task_owner")]
    pub owner: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub stage: Option<String>,
    pub arch: String,
    pub state: String, // "queued" | "leased" | "running" | "succeeded" | "failed" | "canceled"
    pub worker_id: Option<Uuid>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub payload_json: serde_json::Value,
    #[serde(default)]
    pub result_json: serde_json::Value,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Utc>>,
    pub extra_deps: Vec<String>,
    #[serde(default)]
    pub source_prep: Option<SourcePrepOverride>,
    #[serde(default)]
    pub pinned_env: Option<PinnedEnvSnapshot>,
    #[serde(default)]
    pub skip_prep: bool,
}

impl BuildTaskRecord {
    pub fn is_worker_build_task(&self) -> bool {
        self.kind == "build" && self.build_id.is_some()
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.state.as_str(), "succeeded" | "failed" | "canceled")
    }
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
    pub task_logs: Arc<RwLock<HashMap<Uuid, Vec<LogEntry>>>>,
    pub log_channels: Arc<RwLock<HashMap<Uuid, broadcast::Sender<LogEntry>>>>,
    /// Per-`(distro, tag)` locks serializing S3 pull/sign/index/push cycles.
    pub repo_locks: Arc<RwLock<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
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
            self.reap_orphaned_hub_tasks().await;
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
            task_logs: Arc::new(RwLock::new(HashMap::new())),
            log_channels: Arc::new(RwLock::new(HashMap::new())),
            repo_locks: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn acquire_repo_lock(
        &self,
        distro_profile_id: &str,
        tag: &str,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let key = format!("{distro_profile_id}/{tag}");
        let mutex = {
            let mut map = self.repo_locks.write().await;
            map.entry(key)
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        mutex.lock_owned().await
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
            db.insert_build_log(Some(build_id), task_id, stage, stream, &line, now)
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

        if let Some(tid) = task_id {
            let mut tlogs = self.task_logs.write().await;
            tlogs.entry(tid).or_default().push(entry.clone());
        }

        let chans = self.log_channels.read().await;
        if let Some(tx) = chans.get(&build_id) {
            let _ = tx.send(entry);
        }
    }

    pub async fn append_standalone_task_log(
        &self,
        task_id: Uuid,
        build_id: Option<Uuid>,
        stage: &str,
        stream: &str,
        line: String,
    ) {
        if let Some(bid) = build_id {
            self.append_task_log(bid, Some(task_id), stage, stream, line)
                .await;
            return;
        }
        let now = Utc::now();
        let db_id = if let Some(db) = &self.db {
            db.insert_build_log(None, Some(task_id), stage, stream, &line, now)
                .await
                .ok()
        } else {
            None
        };
        let mut tlogs = self.task_logs.write().await;
        let entries = tlogs.entry(task_id).or_default();
        let id = db_id.unwrap_or_else(|| {
            entries
                .last()
                .map(|e| e.id + 1)
                .unwrap_or((entries.len() as u64) + 1)
        });
        entries.push(LogEntry {
            id,
            stage: stage.to_string(),
            stream: stream.to_string(),
            line,
            timestamp: now,
        });
    }

    pub async fn load_or_get_task_logs(&self, task_id: Uuid) -> Vec<LogEntry> {
        {
            let tlogs = self.task_logs.read().await;
            if let Some(entries) = tlogs.get(&task_id)
                && !entries.is_empty()
            {
                return entries.clone();
            }
        }
        if let Some(db) = &self.db
            && let Ok(persisted) = db.load_task_logs(task_id).await
            && !persisted.is_empty()
        {
            let mut tlogs = self.task_logs.write().await;
            let entries = tlogs.entry(task_id).or_default();
            if entries.is_empty() {
                *entries = persisted.clone();
            }
            return entries.clone();
        }
        Vec::new()
    }

    /// Mark in-process Hub tasks left in `running` state by a previous process
    /// restart as `failed` so they do not hang indefinitely in the UI.
    pub async fn reap_orphaned_hub_tasks(&self) -> usize {
        let now = Utc::now();
        let reaped: Vec<BuildTaskRecord> = {
            let mut tasks = self.tasks.write().await;
            let mut out = Vec::new();
            for t in tasks.iter_mut() {
                if Self::is_orphaned_hub_task(t) {
                    t.state = "failed".into();
                    t.stage = Some("interrupted".into());
                    t.error_message = Some("interrupted by hub restart".into());
                    t.finished_at = Some(now);
                    out.push(t.clone());
                }
            }
            out
        };
        if let Some(db) = &self.db {
            for t in &reaped {
                if let Err(e) = db.upsert_task(t).await {
                    tracing::warn!(
                        task_id = %t.id,
                        error = %e,
                        "failed to persist reaped orphaned hub task"
                    );
                }
            }
        }
        if !reaped.is_empty() {
            tracing::warn!(
                count = reaped.len(),
                "reaped orphaned in-process hub task(s) from previous restart"
            );
        }
        reaped.len()
    }

    pub(crate) fn is_orphaned_hub_task(t: &BuildTaskRecord) -> bool {
        t.state == "running"
            && t.worker_id.is_none()
            && t.lease_expires_at.is_none()
            && t.kind != "build"
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_hub_task(
        &self,
        kind: &str,
        method: &str,
        owner: &str,
        label: String,
        arch: &str,
        build_id: Option<Uuid>,
        parent_task_id: Option<Uuid>,
        payload_json: serde_json::Value,
    ) -> BuildTaskRecord {
        let now = Utc::now();
        let task = BuildTaskRecord {
            id: Uuid::new_v4(),
            build_id,
            parent_task_id,
            kind: kind.to_string(),
            method: method.to_string(),
            owner: owner.to_string(),
            label,
            stage: Some("running".into()),
            arch: arch.to_string(),
            state: "running".into(),
            worker_id: None,
            lease_expires_at: None,
            payload_json,
            result_json: serde_json::Value::Object(Default::default()),
            error_message: None,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            extra_deps: Vec::new(),
            source_prep: None,
            pinned_env: None,
            skip_prep: false,
        };
        self.tasks.write().await.push(task.clone());
        if let Some(db) = &self.db
            && let Err(e) = db.upsert_task(&task).await
        {
            tracing::warn!(task_id = %task.id, error = %e, "failed to persist started hub task");
        }
        task
    }

    pub async fn update_task_stage(&self, task_id: Uuid, stage: &str) {
        let updated = {
            let mut tasks = self.tasks.write().await;
            if let Some(t) = tasks.iter_mut().find(|t| t.id == task_id)
                && !t.is_terminal()
            {
                if t.state == "leased" {
                    t.state = "running".into();
                }
                if t.started_at.is_none() {
                    t.started_at = Some(Utc::now());
                }
                t.stage = Some(stage.to_string());
                Some(t.clone())
            } else {
                None
            }
        };
        if let (Some(db), Some(t)) = (&self.db, updated) {
            let _ = db.upsert_task(&t).await;
        }
    }

    pub async fn finish_hub_task(&self, task_id: Uuid, result_json: serde_json::Value) {
        let updated = {
            let mut tasks = self.tasks.write().await;
            if let Some(t) = tasks.iter_mut().find(|t| t.id == task_id) {
                t.state = "succeeded".into();
                t.stage = Some("done".into());
                t.result_json = result_json;
                t.finished_at = Some(Utc::now());
                Some(t.clone())
            } else {
                None
            }
        };
        if let (Some(db), Some(t)) = (&self.db, updated) {
            let _ = db.upsert_task(&t).await;
        }
    }

    pub async fn fail_hub_task(
        &self,
        task_id: Uuid,
        error_message: String,
        result_json: serde_json::Value,
    ) {
        let updated = {
            let mut tasks = self.tasks.write().await;
            if let Some(t) = tasks.iter_mut().find(|t| t.id == task_id) {
                t.state = "failed".into();
                t.stage = Some("error".into());
                t.error_message = Some(error_message);
                t.result_json = result_json;
                t.finished_at = Some(Utc::now());
                Some(t.clone())
            } else {
                None
            }
        };
        if let (Some(db), Some(t)) = (&self.db, updated) {
            let _ = db.upsert_task(&t).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_task(
        kind: &str,
        state: &str,
        worker_id: Option<Uuid>,
        lease_expires_at: Option<DateTime<Utc>>,
    ) -> BuildTaskRecord {
        let now = Utc::now();
        BuildTaskRecord {
            id: Uuid::new_v4(),
            build_id: None,
            parent_task_id: None,
            kind: kind.into(),
            method: "test".into(),
            owner: "scheduler".into(),
            label: "test".into(),
            stage: Some(state.into()),
            arch: "hub".into(),
            state: state.into(),
            worker_id,
            lease_expires_at,
            payload_json: serde_json::json!({}),
            result_json: serde_json::json!({}),
            error_message: None,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            extra_deps: Vec::new(),
            source_prep: None,
            pinned_env: None,
            skip_prep: false,
        }
    }

    #[tokio::test]
    async fn reaps_only_orphaned_in_process_hub_tasks() {
        let data_dir = std::env::temp_dir().join(format!("buildit-reap-{}", Uuid::new_v4()));
        let state = AppState::bootstrap(
            std::env::temp_dir(),
            HubConfig {
                registry: "localhost:5000".into(),
                registry_insecure: true,
                data_dir: data_dir.clone(),
                signer: buildit_core::SignerFileConfig::default(),
                runtime: buildit_core::RuntimeConfig::default(),
                public_base_url: None,
                internal_repo_base_url: "http://127.0.0.1:8080".into(),
                task_lease_secs: 60,
                worker_stale_after_secs: 120,
                auth_required: false,
                real_workers: true,
                s3: None,
                oidc: None,
                sso_user_header: None,
                sso_groups_header: "x-forwarded-groups".into(),
                proxy: buildit_core::ProxyConfig::default(),
            },
            "test-token".into(),
            None,
        );

        let orphan_refresh = sample_task("repo_refresh", "running", None, None);
        let orphan_repo = sample_task("repo", "running", None, None);
        let worker_build = sample_task(
            "build",
            "running",
            Some(Uuid::new_v4()),
            Some(Utc::now()),
        );
        let queued_build = sample_task("build", "queued", None, None);
        let done_hub = sample_task("repo_refresh", "succeeded", None, None);

        *state.tasks.write().await = vec![
            orphan_refresh.clone(),
            orphan_repo.clone(),
            worker_build.clone(),
            queued_build.clone(),
            done_hub.clone(),
        ];

        let count = state.reap_orphaned_hub_tasks().await;
        assert_eq!(count, 2);

        let tasks = state.tasks.read().await;
        for id in [orphan_refresh.id, orphan_repo.id] {
            let t = tasks.iter().find(|t| t.id == id).unwrap();
            assert_eq!(t.state, "failed");
            assert_eq!(t.stage.as_deref(), Some("interrupted"));
            assert_eq!(t.error_message.as_deref(), Some("interrupted by hub restart"));
            assert!(t.finished_at.is_some());
        }
        assert_eq!(
            tasks.iter().find(|t| t.id == worker_build.id).unwrap().state,
            "running"
        );
        assert_eq!(
            tasks.iter().find(|t| t.id == queued_build.id).unwrap().state,
            "queued"
        );
        assert_eq!(
            tasks.iter().find(|t| t.id == done_hub.id).unwrap().state,
            "succeeded"
        );
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
