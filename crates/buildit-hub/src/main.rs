mod api;
mod auth;
mod state;
mod webhook;

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Result;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::api::build_router;
use crate::state::AppState;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let bind = std::env::var("BUILDIT_HUB_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let profiles_dir =
        PathBuf::from(std::env::var("BUILDIT_PROFILES_DIR").unwrap_or_else(|_| "profiles".into()));
    let dev_secrets_dir = PathBuf::from(
        std::env::var("BUILDIT_DEV_SECRETS_DIR").unwrap_or_else(|_| ".dev-secrets".into()),
    );
    let data_dir =
        PathBuf::from(std::env::var("BUILDIT_DATA_DIR").unwrap_or_else(|_| ".buildit-data".into()));
    let registry =
        std::env::var("BUILDIT_REGISTRY").unwrap_or_else(|_| "localhost:5000".into());
    let admin_token =
        std::env::var("BUILDIT_ADMIN_TOKEN").unwrap_or_else(|_| "bi_dev_admin_token".into());

    let state = AppState::bootstrap(profiles_dir, dev_secrets_dir, data_dir, registry, admin_token);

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
    info!(addr = %addr, "buildit-hub listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
