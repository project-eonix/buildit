mod api;
mod auth;
mod db;
mod diagnostics;
mod observability;
mod orchestration;
mod repro;
mod state;
mod supply_chain;
mod webhook;

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Result;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::api::build_router;
use crate::auth::OidcConfig;
use crate::db::Db;
use crate::state::{AppState, HubConfig, S3StoreSettings};

#[tokio::main]
async fn main() -> Result<()> {
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    let otel_endpoint = std::env::var("BUILDIT_OTEL_ENDPOINT").ok();
    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(true)
        .init();
    if let Some(ep) = &otel_endpoint {
        info!(otel_endpoint = %ep, "OpenTelemetry trace correlation enabled");
    }

    let bind = std::env::var("BUILDIT_HUB_BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let profiles_dir =
        PathBuf::from(std::env::var("BUILDIT_PROFILES_DIR").unwrap_or_else(|_| "profiles".into()));
    let dev_secrets_dir = PathBuf::from(
        std::env::var("BUILDIT_DEV_SECRETS_DIR").unwrap_or_else(|_| ".dev-secrets".into()),
    );
    let data_dir =
        PathBuf::from(std::env::var("BUILDIT_DATA_DIR").unwrap_or_else(|_| ".buildit-data".into()));
    let registry =
        std::env::var("BUILDIT_REGISTRY").unwrap_or_else(|_| "127.0.0.1:5000".into());
    let admin_token =
        std::env::var("BUILDIT_ADMIN_TOKEN").unwrap_or_else(|_| "bi_dev_admin_token".into());
    let rpm_signer_image =
        std::env::var("BUILDIT_RPM_SIGNER_IMAGE").unwrap_or_else(|_| "buildit-signer:dev".into());
    let apk_signer_image = std::env::var("BUILDIT_APK_SIGNER_IMAGE").unwrap_or_else(|_| {
        format!("{registry}/buildit-env/alpine-3.24/aarch64:base-test")
    });
    let auth_required = std::env::var("BUILDIT_AUTH_REQUIRED")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let real_workers = std::env::var("BUILDIT_REAL_WORKERS")
        .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
        .unwrap_or(true);

    let db = if let Ok(url) = std::env::var("BUILDIT_DATABASE_URL") {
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

    let s3 = match (
        std::env::var("BUILDIT_S3_ENDPOINT").ok(),
        std::env::var("BUILDIT_S3_BUCKET").ok(),
    ) {
        (Some(endpoint), Some(bucket)) if !endpoint.is_empty() && !bucket.is_empty() => {
            let region =
                std::env::var("BUILDIT_S3_REGION").unwrap_or_else(|_| "us-east-1".into());
            let access_key =
                std::env::var("BUILDIT_S3_ACCESS_KEY").unwrap_or_else(|_| "buildit".into());
            let secret_key = std::env::var("BUILDIT_S3_SECRET_KEY")
                .unwrap_or_else(|_| "buildit_dev_secret".into());
            info!(endpoint = %endpoint, bucket = %bucket, "configured S3/MinIO artifact store");
            Some(S3StoreSettings {
                endpoint,
                bucket,
                region,
                access_key,
                secret_key,
            })
        }
        _ => None,
    };

    let oidc = match (
        std::env::var("BUILDIT_OIDC_ISSUER").ok(),
        std::env::var("BUILDIT_OIDC_CLIENT_ID").ok(),
    ) {
        (Some(issuer), Some(client_id)) if !issuer.is_empty() && !client_id.is_empty() => {
            let hs256_secret = std::env::var("BUILDIT_OIDC_HS256_SECRET").ok();
            let rs256_pubkey_pem = std::env::var("BUILDIT_OIDC_RS256_PUBKEY_FILE")
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok());
            let roles_claim =
                std::env::var("BUILDIT_OIDC_ROLES_CLAIM").unwrap_or_else(|_| "roles".into());
            info!(issuer = %issuer, client_id = %client_id, "enabled OIDC/SSO auth provider");
            Some(OidcConfig {
                issuer,
                client_id,
                hs256_secret,
                rs256_pubkey_pem,
                roles_claim,
            })
        }
        _ => None,
    };
    let sso_user_header = std::env::var("BUILDIT_SSO_HEADER_USER")
        .ok()
        .filter(|s| !s.is_empty());

    let cfg = HubConfig {
        registry,
        data_dir,
        dev_secrets_dir,
        rpm_signer_image,
        apk_signer_image,
        auth_required,
        real_workers,
        s3,
        oidc,
        sso_user_header,
    };
    let state = AppState::bootstrap(profiles_dir, cfg, admin_token, db);
    state.ensure_storage_ready().await;
    state.hydrate_from_db().await;

    let web_dist = PathBuf::from("web/dist");
    let mut app = build_router(state)
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .layer(TraceLayer::new_for_http());

    if web_dist.exists() {
        let index = web_dist.join("index.html");
        app = app.fallback_service(ServeDir::new(web_dist).not_found_service(ServeFile::new(index)));
    }

    let addr: SocketAddr = bind.parse()?;
    info!(addr = %addr, real_workers, auth_required, "buildit-hub listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
