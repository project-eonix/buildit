mod api;
mod auth;
mod db;
mod diagnostics;
mod observability;
mod orchestration;
mod repo_snapshot;
mod repro;
mod state;
mod supply_chain;
mod webhook;

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Result, bail};
use buildit_core::HubFileConfig;
use clap::Parser;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

use crate::api::build_router;
use crate::auth::OidcConfig;
use crate::db::Db;
use crate::state::{AppState, HubConfig, S3StoreSettings};

#[derive(Parser)]
#[command(name = "buildit-hub", about = "Control plane HTTP API and console for buildit")]
struct Cli {
    /// Path to the hub YAML configuration file.
    #[arg(long, env = "BUILDIT_CONFIG")]
    config: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(true)
        .init();

    let cli = Cli::parse();
    let file_cfg = match cli.config {
        Some(path) => {
            info!(path = %path.display(), "loading buildit-hub YAML configuration");
            HubFileConfig::load_yaml(&path)?
        }
        None => {
            warn!("no --config / BUILDIT_CONFIG provided; using default local hub configuration");
            HubFileConfig::default()
        }
    };

    if let Some(ep) = &file_cfg.otel_endpoint {
        info!(otel_endpoint = %ep, "OpenTelemetry trace correlation enabled");
    }

    // Sensitive credentials come exclusively from environment variables (never hardcoded defaults).
    let admin_token = match std::env::var("BUILDIT_ADMIN_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        Some(tok) => tok,
        None => {
            if file_cfg.auth_required
                && file_cfg.oidc.is_none()
                && file_cfg.sso_user_header.is_none()
            {
                bail!(
                    "BUILDIT_ADMIN_TOKEN must be set when auth_required is true and no OIDC/SSO provider is configured"
                );
            }
            let ephemeral = format!("bi_ephemeral_{}", Uuid::new_v4().simple());
            warn!(
                "BUILDIT_ADMIN_TOKEN is not set; generated an ephemeral admin token for this process"
            );
            ephemeral
        }
    };

    let bind_port = file_cfg.bind.rsplit(':').next().unwrap_or("8080");
    let public_base_url = file_cfg
        .public_base_url
        .clone()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());
    let internal_repo_base_url = file_cfg
        .internal_repo_base_url
        .clone()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| public_base_url.clone())
        .unwrap_or_else(|| format!("http://127.0.0.1:{bind_port}"));
    let repo_probe_interval_secs = file_cfg.repo_probe_interval_secs;

    let db = if let Ok(url) = std::env::var("BUILDIT_DATABASE_URL")
        && !url.is_empty()
    {
        match Db::connect(&url).await {
            Ok(db) => Some(db),
            Err(e) => {
                warn!(error = %e, "postgres unavailable, continuing without DB mirror");
                None
            }
        }
    } else {
        None
    };

    let s3 = if let Some(s3_cfg) = file_cfg.s3.as_ref() {
        let access_key = std::env::var("BUILDIT_S3_ACCESS_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("BUILDIT_S3_ACCESS_KEY must be set when s3 storage is configured")
            })?;
        let secret_key = std::env::var("BUILDIT_S3_SECRET_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("BUILDIT_S3_SECRET_KEY must be set when s3 storage is configured")
            })?;
        info!(
            endpoint = %s3_cfg.endpoint,
            bucket = %s3_cfg.bucket,
            "configured S3/MinIO artifact store"
        );
        Some(S3StoreSettings {
            endpoint: s3_cfg.endpoint.clone(),
            bucket: s3_cfg.bucket.clone(),
            region: s3_cfg.region.clone(),
            access_key,
            secret_key,
        })
    } else {
        None
    };

    let oidc = file_cfg.oidc.as_ref().map(|oidc_cfg| {
        let hs256_secret = std::env::var("BUILDIT_OIDC_HS256_SECRET")
            .ok()
            .filter(|s| !s.is_empty());
        let rs256_pubkey_pem = oidc_cfg
            .rs256_pubkey_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok());
        info!(
            issuer = %oidc_cfg.issuer,
            client_id = %oidc_cfg.client_id,
            "enabled OIDC/SSO auth provider"
        );
        OidcConfig {
            issuer: oidc_cfg.issuer.clone(),
            client_id: oidc_cfg.client_id.clone(),
            hs256_secret,
            rs256_pubkey_pem,
            roles_claim: oidc_cfg.roles_claim.clone(),
        }
    });

    if file_cfg.proxy.is_configured() {
        info!(proxy = %file_cfg.proxy.redacted_summary(), "configured outbound proxy for external hub requests");
    }

    let cfg = HubConfig {
        registry: file_cfg.registry.clone(),
        registry_insecure: file_cfg.registry_insecure,
        data_dir: file_cfg.data_dir.clone(),
        signer: file_cfg.signer.clone(),
        runtime: file_cfg.runtime.clone(),
        public_base_url,
        internal_repo_base_url,
        task_lease_secs: file_cfg.task_lease_secs,
        worker_stale_after_secs: file_cfg.worker_stale_after_secs,
        auth_required: file_cfg.auth_required,
        real_workers: file_cfg.real_workers,
        s3,
        oidc,
        sso_user_header: file_cfg.sso_user_header.clone(),
        sso_groups_header: file_cfg.sso_groups_header.clone(),
        proxy: file_cfg.proxy.clone(),
    };
    let state = AppState::bootstrap(file_cfg.profiles_dir.clone(), cfg, admin_token, db);
    // Sweep any leftover ephemeral staging/repo temp dirs from an unclean shutdown.
    let tmp_dir = file_cfg.data_dir.join("tmp");
    if let Ok(entries) = std::fs::read_dir(&tmp_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("repo-") || name.starts_with("stage-") {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    state.ensure_storage_ready().await;
    state.hydrate_from_db().await;
    state.spawn_env_image_size_backfill();
    repo_snapshot::spawn_repo_snapshot_prober(state.clone(), repo_probe_interval_secs);

    let web_dist = file_cfg.web_dist_dir.clone();
    let mut app = build_router(state)
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .layer(TraceLayer::new_for_http());

    if web_dist.exists() {
        app = app.fallback_service(ServeDir::new(&web_dist));
    }

    let addr: SocketAddr = file_cfg.bind.parse()?;
    info!(
        %addr,
        runtime = file_cfg.runtime.kind.as_str(),
        "buildit-hub listening"
    );
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
