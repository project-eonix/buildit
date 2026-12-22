//! Observability (Prometheus metrics exposition) and Multi-Region Mirrors / CDN.

use std::collections::BTreeMap;

use buildit_core::{BuildState, EnvLayerKind};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MirrorRecord {
    pub id: Uuid,
    pub name: String,
    pub region: String,
    pub base_url: String,
    /// "pull" | "push" | "cdn"
    pub sync_mode: String,
    pub enabled: bool,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub last_status: String,
    pub created_at: DateTime<Utc>,
}

/// Render Prometheus text exposition metrics for `GET /metrics`.
pub async fn render_prometheus_metrics(state: &AppState) -> String {
    let builds = state.builds.read().await;
    let envs = state.env_images.read().await;
    let workers = state.workers.read().await;
    let tasks = state.tasks.read().await;
    let chains = state.chain_builds.read().await;
    let mrs = state.mass_rebuilds.read().await;
    let mirrors = state.mirrors.read().await;

    let mut by_state: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut by_distro: BTreeMap<String, usize> = BTreeMap::new();
    let mut cache_hits = 0usize;
    let mut cache_misses = 0usize;
    for b in builds.iter() {
        *by_state.entry(b.state.as_str()).or_default() += 1;
        *by_distro.entry(b.distro_profile_id.clone()).or_default() += 1;
        match b.env_cache_hit {
            Some(true) => cache_hits += 1,
            Some(false) => cache_misses += 1,
            None => {}
        }
    }

    let base_count = envs.iter().filter(|e| e.layer_kind == EnvLayerKind::Base).count();
    let br_count = envs.iter().filter(|e| e.layer_kind == EnvLayerKind::Buildroot).count();
    let total_env_bytes: u64 = envs.iter().map(|e| e.size_bytes).sum();
    let now = Utc::now();
    let stale_after = state.cfg.worker_stale_after_secs;
    let online_workers = workers
        .iter()
        .filter(|w| w.is_online_at(now, stale_after))
        .count();
    let queued_tasks = tasks
        .iter()
        .filter(|t| t.is_worker_build_task() && t.state == "queued")
        .count();
    let leased_tasks = tasks
        .iter()
        .filter(|t| t.is_worker_build_task() && matches!(t.state.as_str(), "leased" | "running"))
        .count();
    let mut active_tasks_by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for t in tasks.iter().filter(|t| !t.is_terminal()) {
        *active_tasks_by_kind.entry(t.kind.clone()).or_default() += 1;
    }
    let active_builds = builds.iter().filter(|b| !b.state.is_terminal()).count();
    let running_chains = chains.iter().filter(|c| c.state == "running").count();
    let running_mrs = mrs.iter().filter(|m| m.state == "running").count();
    let enabled_mirrors = mirrors.iter().filter(|m| m.enabled).count();

    let mut out = String::new();
    out.push_str("# HELP buildit_builds_total Total builds grouped by state.\n");
    out.push_str("# TYPE buildit_builds_total gauge\n");
    for state_name in [
        BuildState::Queued.as_str(),
        BuildState::Preparing.as_str(),
        BuildState::EnvBuilding.as_str(),
        BuildState::Building.as_str(),
        BuildState::Signing.as_str(),
        BuildState::Indexing.as_str(),
        BuildState::Succeeded.as_str(),
        BuildState::Failed.as_str(),
        BuildState::Canceled.as_str(),
    ] {
        let count = by_state.get(state_name).copied().unwrap_or(0);
        out.push_str(&format!(
            "buildit_builds_total{{state=\"{state_name}\"}} {count}\n"
        ));
    }

    out.push_str("# HELP buildit_builds_active Currently active non-terminal builds.\n");
    out.push_str("# TYPE buildit_builds_active gauge\n");
    out.push_str(&format!("buildit_builds_active {active_builds}\n"));

    out.push_str("# HELP buildit_builds_by_distro_total Total builds per distro profile.\n");
    out.push_str("# TYPE buildit_builds_by_distro_total gauge\n");
    for (distro, count) in by_distro {
        out.push_str(&format!(
            "buildit_builds_by_distro_total{{distro=\"{distro}\"}} {count}\n"
        ));
    }

    out.push_str("# HELP buildit_env_cache_hits_total Buildroot OCI cache hits.\n");
    out.push_str("# TYPE buildit_env_cache_hits_total counter\n");
    out.push_str(&format!("buildit_env_cache_hits_total {cache_hits}\n"));

    out.push_str("# HELP buildit_env_cache_misses_total Buildroot OCI cache misses.\n");
    out.push_str("# TYPE buildit_env_cache_misses_total counter\n");
    out.push_str(&format!("buildit_env_cache_misses_total {cache_misses}\n"));

    out.push_str("# HELP buildit_env_images_count Cached OCI images by layer kind.\n");
    out.push_str("# TYPE buildit_env_images_count gauge\n");
    out.push_str(&format!("buildit_env_images_count{{layer=\"base\"}} {base_count}\n"));
    out.push_str(&format!("buildit_env_images_count{{layer=\"buildroot\"}} {br_count}\n"));

    out.push_str("# HELP buildit_env_images_bytes Total bytes of cached OCI env images.\n");
    out.push_str("# TYPE buildit_env_images_bytes gauge\n");
    out.push_str(&format!("buildit_env_images_bytes {total_env_bytes}\n"));

    out.push_str("# HELP buildit_workers_online Number of online build workers.\n");
    out.push_str("# TYPE buildit_workers_online gauge\n");
    out.push_str(&format!("buildit_workers_online {online_workers}\n"));
    out.push_str(&format!("buildit_workers_total {}\n", workers.len()));

    out.push_str("# HELP buildit_tasks_queue_depth Task queue depth by state.\n");
    out.push_str("# TYPE buildit_tasks_queue_depth gauge\n");
    out.push_str(&format!("buildit_tasks_queue_depth{{state=\"queued\"}} {queued_tasks}\n"));
    out.push_str(&format!("buildit_tasks_queue_depth{{state=\"leased\"}} {leased_tasks}\n"));

    out.push_str("# HELP buildit_tasks_active Active non-terminal tasks grouped by kind.\n");
    out.push_str("# TYPE buildit_tasks_active gauge\n");
    for (kind, count) in active_tasks_by_kind {
        out.push_str(&format!(
            "buildit_tasks_active{{kind=\"{kind}\"}} {count}\n"
        ));
    }

    out.push_str("# HELP buildit_orchestration_running Active chain builds and mass rebuilds.\n");
    out.push_str("# TYPE buildit_orchestration_running gauge\n");
    out.push_str(&format!("buildit_orchestration_running{{kind=\"chain\"}} {running_chains}\n"));
    out.push_str(&format!("buildit_orchestration_running{{kind=\"mass_rebuild\"}} {running_mrs}\n"));

    out.push_str("# HELP buildit_mirrors_enabled Enabled multi-region mirrors / CDN endpoints.\n");
    out.push_str("# TYPE buildit_mirrors_enabled gauge\n");
    out.push_str(&format!("buildit_mirrors_enabled {enabled_mirrors}\n"));

    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::state::HubConfig;

    #[tokio::test]
    async fn renders_prometheus_metrics_text() {
        let state = AppState::bootstrap(
            PathBuf::from("../../profiles"),
            HubConfig {
                registry: "127.0.0.1:5000".into(),
                registry_insecure: false,
                data_dir: std::env::temp_dir().join(format!("buildit-obs-{}", Uuid::new_v4())),
                signer: buildit_core::SignerFileConfig {
                    public_keys_dir: PathBuf::from("../../.dev-secrets"),
                    secrets_dir: Some(PathBuf::from("../../.dev-secrets")),
                    ..Default::default()
                },
                runtime: buildit_core::RuntimeConfig::default(),
                public_base_url: None,
                internal_repo_base_url: "http://127.0.0.1:8080".into(),
                task_lease_secs: 1800,
                worker_stale_after_secs: 90,
                max_upload_mb: 512,
                auth_required: false,
                real_workers: true,
                s3: None,
                oidc: None,
                sso_user_header: None,
                sso_groups_header: "x-remote-groups".into(),
                proxy: buildit_core::ProxyConfig::default(),
            },
            "bi_test".into(),
            None,
        );
        let text = render_prometheus_metrics(&state).await;
        assert!(text.contains("buildit_builds_total{state=\"succeeded\"} 0"));
        assert!(text.contains("buildit_env_images_bytes 0"));
        assert!(text.contains("buildit_mirrors_enabled 0"));
    }
}
