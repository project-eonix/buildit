use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use buildit_core::{
    BaseEnvCacheSpec, BuildManifest, BuildState, DistroProfile, ENV_KEY_SCHEMA_VERSION,
    EnvCacheSpec, EnvImageRecord, EnvLayerKind, LogEntry, Role, SourceType, format_oci_ref,
};
use buildit_distro::{driver_for_family, load_profiles_dir};
use buildit_signer::{PublicKeyMeta, discover_dev_public_keys};
use buildit_storage::LocalArtifactStore;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast};
use uuid::Uuid;

use crate::auth::{ApiTokenAuthProvider, AuthChain, bootstrap_admin_token};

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildRecord {
    pub id: Uuid,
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
    pub l2_cache_hit: Option<bool>,
    pub error_summary: Option<String>,
    pub manifest: Option<BuildManifest>,
    pub l2_dockerfile: Option<String>,
    pub l1_dockerfile: Option<String>,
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
    pub branch_pattern: String,
    pub target_name: String,
    #[serde(skip_serializing)]
    pub secret: String,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileDto {
    pub id: String,
    pub raw_yaml: String,
    #[serde(flatten)]
    pub profile: DistroProfile,
}

#[derive(Clone)]
pub struct AppState {
    pub registry: String,
    pub auth: Arc<AuthChain>,
    pub store: Arc<LocalArtifactStore>,
    pub tokens: Arc<RwLock<Vec<ApiTokenRecord>>>,
    pub profiles: Arc<RwLock<Vec<ProfileDto>>>,
    pub tags: Arc<RwLock<Vec<TagRecord>>>,
    pub targets: Arc<RwLock<Vec<TargetRecord>>>,
    pub builds: Arc<RwLock<Vec<BuildRecord>>>,
    pub env_images: Arc<RwLock<Vec<EnvImageRecord>>>,
    pub workers: Arc<RwLock<Vec<WorkerRecord>>>,
    pub keys: Arc<RwLock<Vec<PublicKeyMeta>>>,
    pub webhooks: Arc<RwLock<Vec<WebhookRecord>>>,
    pub audit_logs: Arc<RwLock<Vec<AuditLogEntry>>>,
    pub logs: Arc<RwLock<HashMap<Uuid, Vec<LogEntry>>>>,
    pub log_channels: Arc<RwLock<HashMap<Uuid, broadcast::Sender<LogEntry>>>>,
}

impl AppState {
    pub fn bootstrap(profiles_dir: PathBuf, dev_secrets_dir: PathBuf, data_dir: PathBuf, registry: String, admin_token: String) -> Self {
        let loaded_profiles = load_profiles_dir(&profiles_dir).unwrap_or_default();
        let mut profile_dtos = Vec::new();
        for p in loaded_profiles {
            let id = p.profile_key();
            let raw_yaml = serde_yaml::to_string(&p).unwrap_or_default();
            profile_dtos.push(ProfileDto {
                id,
                raw_yaml,
                profile: p,
            });
        }

        let tokens = Arc::new(RwLock::new(vec![bootstrap_admin_token(&admin_token)]));
        let auth = Arc::new(AuthChain::new(vec![Arc::new(ApiTokenAuthProvider::new(
            tokens.clone(),
        ))]));

        let tags = vec![
            TagRecord {
                id: Uuid::new_v4(),
                name: "f44-stable".into(),
                distro_profile_id: "fedora-44".into(),
                parent_tags: vec![],
                locked: false,
                description: "Fedora 44 正式发布源".into(),
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "f44-candidate".into(),
                distro_profile_id: "fedora-44".into(),
                parent_tags: vec!["f44-stable".into()],
                locked: false,
                description: "Fedora 44 候选验证源".into(),
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "f44-build".into(),
                distro_profile_id: "fedora-44".into(),
                parent_tags: vec!["f44-stable".into()],
                locked: true,
                description: "Fedora 44 buildroot 依赖标签".into(),
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "alpine-3.24-stable".into(),
                distro_profile_id: "alpine-3.24".into(),
                parent_tags: vec![],
                locked: false,
                description: "Alpine 3.24 正式发布源".into(),
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "alpine-3.24-candidate".into(),
                distro_profile_id: "alpine-3.24".into(),
                parent_tags: vec!["alpine-3.24-stable".into()],
                locked: false,
                description: "Alpine 3.24 候选验证源".into(),
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "alpine-3.24-build".into(),
                distro_profile_id: "alpine-3.24".into(),
                parent_tags: vec!["alpine-3.24-stable".into()],
                locked: true,
                description: "Alpine 3.24 buildroot 依赖标签".into(),
            },
        ];

        let targets = vec![
            TargetRecord {
                id: Uuid::new_v4(),
                name: "f44-release".into(),
                distro_profile_id: "fedora-44".into(),
                build_tag: "f44-build".into(),
                dest_tag: "f44-candidate".into(),
                enabled_arches: vec!["x86_64".into(), "aarch64".into()],
            },
            TargetRecord {
                id: Uuid::new_v4(),
                name: "alpine-3.24-release".into(),
                distro_profile_id: "alpine-3.24".into(),
                build_tag: "alpine-3.24-build".into(),
                dest_tag: "alpine-3.24-candidate".into(),
                enabled_arches: vec!["x86_64".into(), "aarch64".into()],
            },
        ];

        let keys = discover_dev_public_keys(&dev_secrets_dir);
        let now = Utc::now();
        let workers = vec![
            WorkerRecord {
                id: Uuid::new_v4(),
                name: "worker-amd64-01".into(),
                arch: "x86_64".into(),
                runtime_kind: "docker".into(),
                concurrency: 2,
                active_tasks: 0,
                status: "online".into(),
                last_heartbeat_at: now,
            },
            WorkerRecord {
                id: Uuid::new_v4(),
                name: "worker-arm64-01".into(),
                arch: "aarch64".into(),
                runtime_kind: "docker".into(),
                concurrency: 2,
                active_tasks: 0,
                status: "online".into(),
                last_heartbeat_at: now,
            },
        ];

        let mut env_images = Vec::new();
        let mut builds = Vec::new();
        let mut logs_map = HashMap::new();

        // Seed one Alpine 3.24 build of org/samplepkg so UI renders real data immediately.
        if let Some(alp) = profile_dtos.iter().find(|p| p.id == "alpine-3.24") {
            let driver = driver_for_family(alp.profile.family);
            let snap = "snap-alp-3.24-0001";
            let base = BaseEnvCacheSpec::from_profile(&alp.profile, "aarch64", snap, driver.driver_version());
            let base_key = base.compute_key();
            let deps = vec!["iproute2".into(), "make".into(), "python3".into()];
            let env_spec = EnvCacheSpec::from_base_and_deps(&base, &deps, Default::default());
            let env_key = env_spec.compute_key();
            let l2_ref = format_oci_ref(&registry, "alpine-3.24", "aarch64", &format!("base-{}", &base_key[..16]));
            let l1_ref = format_oci_ref(&registry, "alpine-3.24", "aarch64", &env_key[..16]);
            let l2_df = driver.render_l2_dockerfile(&base, &alp.profile).ok();
            let l1_df = driver.render_l1_dockerfile(&l2_ref, &env_spec, &alp.profile).ok();

            env_images.push(EnvImageRecord {
                env_key: base_key.clone(),
                layer_kind: EnvLayerKind::L2Base,
                parent_env_key: None,
                distro_profile_id: "alpine-3.24".into(),
                arch: "aarch64".into(),
                buildroot_mode: alp.profile.buildroot.mode,
                repo_snapshot_id: Some(snap.into()),
                oci_ref: l2_ref.clone(),
                oci_digest: None,
                deps: alp.profile.buildroot.base_packages.clone(),
                size_bytes: 94 * 1024 * 1024,
                hit_count: 5,
                pinned: true,
                last_used_at: now,
                created_at: now,
            });
            env_images.push(EnvImageRecord {
                env_key: env_key.clone(),
                layer_kind: EnvLayerKind::L1Env,
                parent_env_key: Some(base_key.clone()),
                distro_profile_id: "alpine-3.24".into(),
                arch: "aarch64".into(),
                buildroot_mode: alp.profile.buildroot.mode,
                repo_snapshot_id: Some(snap.into()),
                oci_ref: l1_ref.clone(),
                oci_digest: None,
                deps: deps.clone(),
                size_bytes: 162 * 1024 * 1024,
                hit_count: 3,
                pinned: false,
                last_used_at: now,
                created_at: now,
            });

            let build_id = Uuid::new_v4();
            let manifest = BuildManifest {
                schema_version: ENV_KEY_SCHEMA_VERSION,
                distro_profile_id: "alpine-3.24".into(),
                arch: "aarch64".into(),
                buildroot_mode: alp.profile.buildroot.mode,
                base_env_key: base_key,
                env_key: env_key.clone(),
                env_image_ref: l1_ref,
                env_image_digest: None,
                env_cache_hit: true,
                l2_cache_hit: true,
                repo_snapshot_id: snap.into(),
                source_uri: "https://git.example.com/org/samplepkg".into(),
                source_ref: "v0.1.0".into(),
                source_commit: Some("6c312cf931bbe0bdb73387662581c87ff798c7a3".into()),
                source_sha256: None,
                resolved_build_deps: deps,
                network_isolated: true,
                built_at: now,
            };
            builds.push(BuildRecord {
                id: build_id,
                target_name: "alpine-3.24-release".into(),
                distro_profile_id: "alpine-3.24".into(),
                package_name: "samplepkg".into(),
                nvr: "samplepkg-0.1.0-r0".into(),
                is_scratch: false,
                source_type: SourceType::Git,
                source_uri: "https://git.example.com/org/samplepkg".into(),
                source_ref: "v0.1.0".into(),
                source_commit: Some("6c312cf931bbe0bdb73387662581c87ff798c7a3".into()),
                arches: vec!["aarch64".into()],
                tags: vec!["alpine-3.24-candidate".into()],
                state: BuildState::Succeeded,
                env_key: Some(env_key),
                env_cache_hit: Some(true),
                l2_cache_hit: Some(true),
                error_summary: None,
                manifest: Some(manifest),
                l2_dockerfile: l2_df,
                l1_dockerfile: l1_df,
                created_by: "admin".into(),
                created_at: now,
                finished_at: Some(now),
            });
            logs_map.insert(
                build_id,
                vec![
                    LogEntry {
                        id: 1,
                        stage: "prep".into(),
                        stream: "system".into(),
                        line: "[stage0] sandboxed APKBUILD dependency extraction (network=none)".into(),
                        timestamp: now,
                    },
                    LogEntry {
                        id: 2,
                        stage: "env".into(),
                        stream: "system".into(),
                        line: "[cache] L1 HIT — reusing repo-scratch buildroot image (TUNA mirror snapshot)".into(),
                        timestamp: now,
                    },
                    LogEntry {
                        id: 3,
                        stage: "build".into(),
                        stream: "stdout".into(),
                        line: "[stage2] network=none | build target: samplepkg-0.1.0-r0 (seed record; submit a new build to run live pipeline)".into(),
                        timestamp: now,
                    },
                    LogEntry {
                        id: 4,
                        stage: "sign".into(),
                        stream: "system".into(),
                        line: "[signer] isolated abuild-sign + apk index completed (demo seed)".into(),
                        timestamp: now,
                    },
                ],
            );
        }

        Self {
            registry,
            auth,
            store: Arc::new(LocalArtifactStore::new(data_dir)),
            tokens,
            profiles: Arc::new(RwLock::new(profile_dtos)),
            tags: Arc::new(RwLock::new(tags)),
            targets: Arc::new(RwLock::new(targets)),
            builds: Arc::new(RwLock::new(builds)),
            env_images: Arc::new(RwLock::new(env_images)),
            workers: Arc::new(RwLock::new(workers)),
            keys: Arc::new(RwLock::new(keys)),
            webhooks: Arc::new(RwLock::new(vec![])),
            audit_logs: Arc::new(RwLock::new(vec![])),
            logs: Arc::new(RwLock::new(logs_map)),
            log_channels: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn append_log(&self, build_id: Uuid, stage: &str, stream: &str, line: String) {
        let mut logs = self.logs.write().await;
        let entries = logs.entry(build_id).or_default();
        let entry = LogEntry {
            id: (entries.len() as u64) + 1,
            stage: stage.to_string(),
            stream: stream.to_string(),
            line,
            timestamp: Utc::now(),
        };
        entries.push(entry.clone());
        drop(logs);

        let chans = self.log_channels.read().await;
        if let Some(tx) = chans.get(&build_id) {
            let _ = tx.send(entry);
        }
    }

    pub async fn record_audit(&self, actor: &str, action: &str, resource_type: &str, resource_id: &str) {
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
    }
}
