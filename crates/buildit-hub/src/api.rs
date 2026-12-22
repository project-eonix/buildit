use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::path::{Component, Path as StdPath, PathBuf};
use std::time::Duration;

use axum::extract::multipart::MultipartError;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use buildit_core::{
    BaseEnvCacheSpec, BuildManifest, BuildState, CompileCacheMode, DistroFamily,
    ENV_KEY_SCHEMA_VERSION, EnvCacheSpec, EnvImageRecord, EnvLayerKind, Principal, Role,
    SecretMount, SignAlgo, SourcePrepOverride, SourceType, format_oci_ref,
};
use buildit_distro::{driver_for_family, parse_and_validate_profile};
use buildit_signer::{
    SignerRunConfig, index_custom_repo, sign_and_index_apk_repo, sign_and_index_rpm_repo,
};
use chrono::Utc;
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;
use tracing::{error, info};
use uuid::Uuid;

use crate::auth::{
    SESSION_COOKIE_NAME, SESSION_TTL_SECS, extract_session_cookie, hash_token,
};
use crate::diagnostics::{BuildDiagnostics, analyze_build_diagnostics, plan_env_image_gc};
use crate::observability::{MirrorRecord, render_prometheus_metrics};
use crate::orchestration::{
    ChainBuildRecord, ChainNodeRecord, ChainNodeSpec, MassRebuildRecord, MassRebuildWave,
    advance_chain_on_build_finish, validate_chain_dag,
};
use crate::repro::{ReproReport, compare_builds};
use crate::state::{
    ApiTokenRecord, AppState, BuildArtifactDto, BuildRecord, BuildTaskRecord, PackageRecord,
    PinnedEnvSnapshot, ProfileDto, TagPackageRecord, TagRecord, TargetRecord, WebSessionRecord,
    WebhookDto, WebhookRecord, WorkerRecord,
};
use crate::supply_chain::{
    generate_cyclonedx_sbom, generate_slsa_provenance, generate_spdx_sbom,
};
use crate::webhook::{
    CommitStatusState, WebhookEvent, branch_matches_pattern,
    build_commit_status_request_for_state, derive_package_name, format_webhook_nvr,
    is_supported_provider, normalize_repo_url, parse_webhook_event, resolve_nvr_from_artifacts,
    send_commit_status, verify_hmac_sha256, verify_shared_token,
};

pub fn build_router(state: AppState) -> Router {
    let max_upload_bytes =
        usize::try_from(state.cfg.max_upload_mb.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX);
    Router::new()
        .route("/healthz", get(healthz))
        .route("/metrics", get(prometheus_metrics))
        // Auth
        .route("/api/v1/auth/status", get(auth_status))
        .route("/api/v1/auth/login", post(auth_login))
        .route("/api/v1/auth/logout", post(auth_logout))
        .route("/api/v1/auth/me", get(auth_me))
        .route("/api/v1/auth/tokens", get(list_tokens).post(create_token))
        .route("/api/v1/auth/tokens/{id}", delete(delete_token))
        // Overview
        .route("/api/v1/overview", get(overview))
        // Distro profiles
        .route(
            "/api/v1/distros/profiles",
            get(list_profiles).post(import_profile),
        )
        // Tags & targets
        .route("/api/v1/tags", get(list_tags).post(create_tag))
        .route(
            "/api/v1/tags/{tag}/packages",
            get(list_tag_packages).post(add_tag_package),
        )
        .route("/api/v1/tags/{tag}/repo", get(get_tag_repo))
        .route("/api/v1/tags/{tag}/promote", post(promote_build))
        .route("/api/v1/repos", get(list_tag_repos))
        .route("/api/v1/targets", get(list_targets).post(create_target))
        // Side-tags
        .route("/api/v1/side-tags", get(list_side_tags).post(create_side_tag))
        .route("/api/v1/side-tags/{name}", delete(delete_side_tag))
        .route("/api/v1/side-tags/{name}/merge", post(merge_side_tag))
        // Chain builds (DAG)
        .route("/api/v1/chains", get(list_chains).post(create_chain))
        .route("/api/v1/chains/{id}", get(get_chain))
        .route("/api/v1/chains/{id}/cancel", post(cancel_chain))
        // Mass rebuilds
        .route(
            "/api/v1/mass-rebuilds",
            get(list_mass_rebuilds).post(create_mass_rebuild),
        )
        .route("/api/v1/mass-rebuilds/{id}", get(get_mass_rebuild))
        .route(
            "/api/v1/mass-rebuilds/{id}/cancel",
            post(cancel_mass_rebuild),
        )
        // First-class packages
        .route("/api/v1/packages", get(list_packages).post(create_package))
        .route("/api/v1/packages/{name}", get(get_package))
        .route(
            "/api/v1/packages/{name}/impacted-builds",
            get(list_impacted_builds),
        )
        // Builds & logs
        .route("/api/v1/builds", get(list_builds).post(submit_build))
        .route(
            "/api/v1/builds/upload",
            post(upload_build).layer(DefaultBodyLimit::max(max_upload_bytes)),
        )
        .route("/api/v1/builds/{id}", get(get_build))
        .route("/api/v1/builds/{id}/cancel", post(cancel_build))
        .route("/api/v1/builds/{id}/rebuild", post(rebuild_build))
        .route("/api/v1/builds/{id}/logs", get(get_build_logs))
        .route("/api/v1/builds/{id}/logs/stream", get(stream_build_logs))
        .route("/api/v1/builds/{id}/sbom", get(get_build_sbom))
        .route("/api/v1/builds/{id}/provenance", get(get_build_provenance))
        .route("/api/v1/builds/{id}/verify-repro", post(verify_build_repro))
        .route(
            "/api/v1/builds/{id}/reproducibility",
            get(list_build_repro_reports),
        )
        .route("/api/v1/builds/{id}/diagnostics", get(get_build_diagnostics))
        // Env cache & repository snapshots
        .route("/api/v1/repo-snapshots", get(list_repo_snapshots))
        .route("/api/v1/repo-snapshots/refresh", post(refresh_repo_snapshots))
        .route("/api/v1/env-images", get(list_env_images))
        .route(
            "/api/v1/env-images/{env_key}/packages",
            get(list_env_image_packages),
        )
        .route("/api/v1/env-images/{env_key}/pin", post(toggle_pin_env_image))
        .route("/api/v1/env-images/warm", post(warm_env_images))
        .route("/api/v1/env-images/gc", post(gc_env_images))
        // Keys & audit
        .route("/api/v1/keys", get(list_keys))
        .route("/keys/{key_file}", get(export_public_key))
        .route("/api/v1/audit", get(list_audit_logs))
        // Workers & unified task queue
        .route("/api/v1/workers", get(list_workers))
        .route("/api/v1/workers/{id}", delete(delete_worker))
        .route("/api/v1/workers/register", post(register_worker))
        .route("/api/v1/workers/{id}/heartbeat", post(worker_heartbeat))
        .route("/api/v1/workers/{id}/lease", post(lease_task))
        .route("/api/v1/tasks", get(list_tasks))
        .route("/api/v1/tasks/{id}", get(get_task))
        .route("/api/v1/tasks/{id}/logs", get(get_task_logs).post(push_task_log))
        .route("/api/v1/tasks/{id}/source", get(download_task_source))
        .route("/api/v1/tasks/{id}/cancel", post(cancel_task))
        .route(
            "/api/v1/tasks/{id}/artifacts",
            post(upload_task_artifact).layer(DefaultBodyLimit::max(max_upload_bytes)),
        )
        .route("/api/v1/tasks/{id}/complete", post(complete_task))
        .route("/api/v1/tasks/{id}/fail", post(fail_task))
        // Webhooks
        .route("/api/v1/webhooks", get(list_webhooks).post(create_webhook))
        .route(
            "/api/v1/webhooks/{id}",
            patch(update_webhook).delete(delete_webhook),
        )
        .route("/api/v1/webhooks/{provider}/{id}", post(receive_webhook))
        // Multi-region mirrors & CDN
        .route("/api/v1/mirrors", get(list_mirrors).post(upsert_mirror))
        .route("/api/v1/mirrors/{id}", delete(delete_mirror))
        .route("/api/v1/mirrors/{id}/sync", post(sync_mirror))
        // Artifacts & served package repositories
        .route("/artifacts/{build_id}/{filename}", get(download_artifact))
        .route("/repo", get(serve_repo_root))
        .route("/repo/", get(serve_repo_root))
        .route("/repo/{distro}", get(serve_repo_distro))
        .route("/repo/{distro}/", get(serve_repo_distro))
        .route("/repo/{distro}/{tag}/mirrorlist", get(serve_mirrorlist))
        .route("/repo/{distro}/{tag}", get(serve_repo_tag))
        .route("/repo/{distro}/{tag}/", get(serve_repo_tag))
        .route("/repo/{distro}/{tag}/{*path}", get(serve_repo_entry))
        .with_state(state)
}

async fn require_principal(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Principal, (StatusCode, Json<serde_json::Value>)> {
    match state.auth.authenticate(headers).await {
        Ok(Some(p)) => Ok(p),
        Ok(None) if !state.cfg.auth_required => Ok(Principal::anonymous()),
        Ok(None) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "authentication required (Bearer token)" })),
        )),
        Err(e) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    let db_ok = match &state.db {
        Some(db) => db.ping().await,
        None => false,
    };
    Json(json!({
        "status": "ok",
        "service": "buildit-hub",
        "postgres_connected": db_ok,
        "real_workers": state.cfg.real_workers,
    }))
}

fn request_uses_https(state: &AppState, headers: &HeaderMap) -> bool {
    if let Some(proto) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        && proto.eq_ignore_ascii_case("https")
    {
        return true;
    }
    state
        .cfg
        .public_base_url
        .as_deref()
        .is_some_and(|u| u.starts_with("https://"))
}

fn format_session_cookie(value: &str, max_age_secs: i64, secure: bool) -> String {
    let mut cookie = format!(
        "{SESSION_COOKIE_NAME}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}"
    );
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

fn configured_auth_methods(state: &AppState) -> Vec<&'static str> {
    let mut methods = vec!["token"];
    if state.cfg.oidc.is_some() {
        methods.push("oidc");
    }
    if state.cfg.sso_user_header.is_some() {
        methods.push("sso-header");
    }
    methods
}

fn no_store_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    h
}

async fn auth_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let had_cookie = extract_session_cookie(&headers).is_some();
    let (principal, clear_stale_cookie) = match state.auth.authenticate(&headers).await {
        Ok(Some(p)) => (Some(p), false),
        Ok(None) if !state.cfg.auth_required => (Some(Principal::anonymous()), had_cookie),
        Ok(None) | Err(_) => (None, had_cookie),
    };
    let mut resp_headers = no_store_headers();
    if clear_stale_cookie {
        let cookie = format_session_cookie("", 0, request_uses_https(&state, &headers));
        if let Ok(val) = http::HeaderValue::from_str(&cookie) {
            resp_headers.insert(http::header::SET_COOKIE, val);
        }
    }
    (
        StatusCode::OK,
        resp_headers,
        Json(json!({
            "auth_required": state.cfg.auth_required,
            "methods": configured_auth_methods(&state),
            "principal": principal,
            "session_ttl_secs": SESSION_TTL_SECS,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct AuthLoginReq {
    token: String,
}

async fn auth_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AuthLoginReq>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let trimmed = req.token.trim();
    if trimmed.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "token must not be empty" })),
        ));
    }

    // Authenticate via the configured AuthChain using a synthetic Bearer header
    // so API tokens and OIDC JWTs are validated identically through AuthProvider.
    let mut bearer_headers = HeaderMap::new();
    let header_val = http::HeaderValue::from_str(&format!("Bearer {trimmed}")).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid token characters" })),
        )
    })?;
    bearer_headers.insert(http::header::AUTHORIZATION, header_val);

    let principal = match state.auth.authenticate(&bearer_headers).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "invalid credentials" })),
            ));
        }
        Err(e) => {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": e.to_string() })),
            ));
        }
    };

    // Track the originating API token ID (if any) so revoking the token
    // immediately cascades to all web sessions minted from it.
    let candidate_hash = hash_token(trimmed);
    let source_token_id = {
        let guard = state.tokens.read().await;
        guard.iter().find_map(|rec| {
            let eq: bool = candidate_hash
                .as_bytes()
                .ct_eq(rec.token_hash.as_bytes())
                .into();
            if eq { Some(rec.id) } else { None }
        })
    };

    let now = Utc::now();
    let expires_at = now + chrono::Duration::seconds(SESSION_TTL_SECS);
    let raw_session = format!("bs_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let session_rec = WebSessionRecord {
        id: Uuid::new_v4(),
        token_hash: hash_token(&raw_session),
        subject: principal.subject.clone(),
        display_name: principal.display_name.clone(),
        roles: principal.roles.clone(),
        auth_provider: principal.provider.clone(),
        source_token_id,
        created_at: now,
        expires_at,
    };

    {
        let mut sessions = state.sessions.write().await;
        sessions.retain(|s| s.expires_at > now);
        sessions.push(session_rec.clone());
    }
    if let Some(db) = &state.db
        && let Err(e) = db.insert_web_session(&session_rec).await
    {
        tracing::warn!(error = %e, "failed to persist web session to postgres");
    }
    state
        .record_audit(&principal.subject, "web_login", "session", &session_rec.id.to_string())
        .await;

    let session_principal = Principal {
        subject: principal.subject,
        display_name: principal.display_name,
        roles: principal.roles,
        provider: "session".into(),
    };

    let mut resp_headers = no_store_headers();
    let cookie = format_session_cookie(
        &raw_session,
        SESSION_TTL_SECS,
        request_uses_https(&state, &headers),
    );
    if let Ok(val) = http::HeaderValue::from_str(&cookie) {
        resp_headers.insert(http::header::SET_COOKIE, val);
    }

    Ok((
        StatusCode::OK,
        resp_headers,
        Json(json!({
            "principal": session_principal,
            "expires_at": expires_at,
        })),
    )
        .into_response())
}

async fn auth_logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(raw) = extract_session_cookie(&headers) {
        let candidate_hash = hash_token(&raw);
        let removed_actor = {
            let mut sessions = state.sessions.write().await;
            let mut actor = None;
            sessions.retain(|s| {
                let eq: bool = candidate_hash
                    .as_bytes()
                    .ct_eq(s.token_hash.as_bytes())
                    .into();
                if eq {
                    actor = Some((s.subject.clone(), s.id));
                    false
                } else {
                    true
                }
            });
            actor
        };
        if let Some(db) = &state.db {
            let _ = db.delete_web_session_by_hash(&candidate_hash).await;
        }
        if let Some((subject, session_id)) = removed_actor {
            state
                .record_audit(&subject, "web_logout", "session", &session_id.to_string())
                .await;
        }
    }

    let mut resp_headers = no_store_headers();
    let cookie = format_session_cookie("", 0, request_uses_https(&state, &headers));
    if let Ok(val) = http::HeaderValue::from_str(&cookie) {
        resp_headers.insert(http::header::SET_COOKIE, val);
    }
    (
        StatusCode::OK,
        resp_headers,
        Json(json!({ "logged_out": true })),
    )
        .into_response()
}

async fn auth_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    Ok((StatusCode::OK, no_store_headers(), Json(p)).into_response())
}

#[derive(Deserialize)]
struct CreateTokenReq {
    name: String,
    #[serde(default = "default_roles")]
    roles: Vec<Role>,
}
fn default_roles() -> Vec<Role> {
    vec![Role::Maintainer]
}

async fn list_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if !p.has_role(Role::Admin) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin role required" })),
        ));
    }
    let tokens = state.tokens.read().await.clone();
    Ok((StatusCode::OK, no_store_headers(), Json(tokens)).into_response())
}

async fn create_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateTokenReq>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if !p.has_role(Role::Admin) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin role required" })),
        ));
    }
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "token name must not be empty" })),
        ));
    }
    let roles = if req.roles.is_empty() {
        default_roles()
    } else {
        req.roles
    };
    let raw = format!("bi_{}", Uuid::new_v4().simple());
    let rec = ApiTokenRecord {
        id: Uuid::new_v4(),
        name,
        owner: p.subject.clone(),
        token_prefix: raw[..10].to_string(),
        token_hash: hash_token(&raw),
        roles,
        created_at: Utc::now(),
        is_bootstrap: false,
    };
    let id = rec.id;
    state.tokens.write().await.push(rec.clone());
    if let Some(db) = &state.db
        && let Err(e) = db.upsert_api_token(&rec).await
    {
        tracing::warn!(error = %e, token_id = %id, "failed to persist api token to postgres");
    }
    state
        .record_audit(&p.subject, "create_token", "api_token", &id.to_string())
        .await;
    Ok((
        StatusCode::CREATED,
        no_store_headers(),
        Json(json!({
            "id": id,
            "name": rec.name,
            "token_prefix": rec.token_prefix,
            "roles": rec.roles,
            "token": raw,
        })),
    )
        .into_response())
}

async fn delete_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if !p.has_role(Role::Admin) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin role required" })),
        ));
    }
    let found = {
        let mut tokens = state.tokens.write().await;
        if let Some(pos) = tokens.iter().position(|t| t.id == id) {
            if tokens[pos].is_bootstrap {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": "cannot revoke bootstrap admin token; rotate BUILDIT_ADMIN_TOKEN instead"
                    })),
                ));
            }
            tokens.remove(pos);
            true
        } else {
            false
        }
    };
    if !found {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "api token not found" })),
        ));
    }
    // Cascade revocation to any active web sessions minted from this token.
    state
        .sessions
        .write()
        .await
        .retain(|s| s.source_token_id != Some(id));
    if let Some(db) = &state.db {
        let _ = db.delete_web_sessions_by_token(id).await;
        let _ = db.delete_api_token(id).await;
    }
    state
        .record_audit(&p.subject, "revoke_token", "api_token", &id.to_string())
        .await;
    Ok(StatusCode::NO_CONTENT)
}

async fn overview(State(state): State<AppState>) -> Json<serde_json::Value> {
    let builds = state.builds.read().await;
    let envs = state.env_images.read().await;
    let workers = state.workers.read().await;
    let profiles = state.profiles.read().await;
    let packages = state.packages.read().await;
    let active_tasks = state
        .tasks
        .read()
        .await
        .iter()
        .filter(|t| !t.is_terminal())
        .count();

    let total_builds = builds.len();
    let succeeded = builds
        .iter()
        .filter(|b| b.state == BuildState::Succeeded)
        .count();
    let active = builds.iter().filter(|b| !b.state.is_terminal()).count();
    let cache_hits = builds
        .iter()
        .filter(|b| b.env_cache_hit == Some(true))
        .count();
    let cache_hit_rate = if total_builds > 0 {
        (cache_hits as f64 / total_builds as f64) * 100.0
    } else {
        0.0
    };
    let total_env_bytes: u64 = envs.iter().map(|e| e.size_bytes).sum();
    let now = Utc::now();
    let stale_after = state.cfg.worker_stale_after_secs;
    let online_workers = workers
        .iter()
        .filter(|w| w.is_online_at(now, stale_after))
        .count();

    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "total_builds": total_builds,
        "succeeded_builds": succeeded,
        "active_builds": active,
        "active_tasks": active_tasks,
        "cache_hit_rate": (cache_hit_rate * 10.0).round() / 10.0,
        "env_image_count": envs.len(),
        "env_storage_bytes": total_env_bytes,
        "online_workers": online_workers,
        "distro_count": profiles.len(),
        "package_count": packages.len(),
    }))
}

async fn list_profiles(State(state): State<AppState>) -> Json<Vec<ProfileDto>> {
    Json(state.profiles.read().await.clone())
}

#[derive(Deserialize)]
struct ImportProfileReq {
    yaml: String,
}

async fn import_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ImportProfileReq>,
) -> Result<Json<ProfileDto>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let parsed = parse_and_validate_profile(&req.yaml).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
    })?;
    let dto = ProfileDto::from_profile(req.yaml, parsed);
    if let Some(db) = &state.db {
        let _ = db
            .upsert_profile(&dto.id, &dto.profile, &dto.raw_yaml)
            .await;
    }
    let mut guard = state.profiles.write().await;
    guard.retain(|item| item.id != dto.id);
    guard.push(dto.clone());
    guard.sort_by(|a, b| a.id.cmp(&b.id));
    drop(guard);
    state
        .record_audit(&p.subject, "import_profile", "distro_profile", &dto.id)
        .await;
    Ok(Json(dto))
}

async fn list_tags(State(state): State<AppState>) -> Json<Vec<TagRecord>> {
    Json(state.tags.read().await.clone())
}

async fn list_packages(State(state): State<AppState>) -> Json<Vec<serde_json::Value>> {
    let pkgs = state.packages.read().await;
    let tag_pkgs = state.tag_packages.read().await;
    let builds = state.builds.read().await;
    let out = pkgs
        .iter()
        .map(|p| {
            let allowed_tags: Vec<String> = tag_pkgs
                .iter()
                .filter(|tp| tp.package_name == p.name && !tp.blocked)
                .map(|tp| tp.tag_name.clone())
                .collect();
            let build_count = builds.iter().filter(|b| b.package_name == p.name).count();
            let succeeded_count = builds
                .iter()
                .filter(|b| b.package_name == p.name && b.state == BuildState::Succeeded)
                .count();
            let distros: Vec<String> = {
                let mut set = std::collections::BTreeSet::new();
                for b in builds.iter().filter(|b| b.package_name == p.name) {
                    set.insert(b.distro_profile_id.clone());
                }
                set.into_iter().collect()
            };
            json!({
                "id": p.id,
                "name": p.name,
                "description": p.description,
                "upstream_repo_url": p.upstream_repo_url,
                "default_ref": p.default_ref,
                "owner": p.owner,
                "source_prep": p.source_prep,
                "created_at": p.created_at,
                "allowed_tags": allowed_tags,
                "build_count": build_count,
                "succeeded_count": succeeded_count,
                "distros": distros,
            })
        })
        .collect();
    Json(out)
}

#[derive(Deserialize)]
struct CreatePackageReq {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    upstream_repo_url: String,
    #[serde(default = "default_main")]
    default_ref: String,
    #[serde(default = "default_owner")]
    owner: String,
    #[serde(default)]
    source_prep: BTreeMap<String, SourcePrepOverride>,
}
fn default_main() -> String {
    "main".into()
}
fn default_owner() -> String {
    "admin".into()
}

async fn create_package(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreatePackageReq>,
) -> Result<(StatusCode, Json<PackageRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if req.name.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "package name is required" })),
        ));
    }
    let rec = {
        let mut pkgs = state.packages.write().await;
        if let Some(existing) = pkgs.iter_mut().find(|x| x.name == req.name) {
            existing.description = req.description;
            existing.upstream_repo_url = req.upstream_repo_url;
            existing.default_ref = req.default_ref;
            existing.owner = req.owner;
            if !req.source_prep.is_empty() {
                existing.source_prep = req.source_prep;
            }
            existing.clone()
        } else {
            let r = PackageRecord {
                id: Uuid::new_v4(),
                name: req.name,
                description: req.description,
                upstream_repo_url: req.upstream_repo_url,
                default_ref: req.default_ref,
                owner: req.owner,
                source_prep: req.source_prep,
                created_at: Utc::now(),
            };
            pkgs.push(r.clone());
            r
        }
    };
    if let Some(db) = &state.db {
        let _ = db
            .upsert_package(
                rec.id,
                &rec.name,
                &rec.description,
                &rec.upstream_repo_url,
                &rec.default_ref,
                &rec.owner,
                &rec.source_prep,
            )
            .await;
    }
    state
        .record_audit(&p.subject, "upsert_package", "package", &rec.name)
        .await;
    Ok((StatusCode::CREATED, Json(rec)))
}

async fn get_package(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let pkg = state
        .packages
        .read()
        .await
        .iter()
        .find(|p| p.name == name)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    let tag_bindings: Vec<TagPackageRecord> = state
        .tag_packages
        .read()
        .await
        .iter()
        .filter(|tp| tp.package_name == name)
        .cloned()
        .collect();
    let mut builds: Vec<BuildRecord> = state
        .builds
        .read()
        .await
        .iter()
        .filter(|b| b.package_name == name)
        .cloned()
        .collect();
    builds.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(Json(json!({
        "package": pkg,
        "tag_bindings": tag_bindings,
        "builds": builds,
    })))
}

async fn list_tag_packages(
    State(state): State<AppState>,
    Path(tag): Path<String>,
) -> Json<Vec<TagPackageRecord>> {
    let rows = state
        .tag_packages
        .read()
        .await
        .iter()
        .filter(|tp| tp.tag_name == tag)
        .cloned()
        .collect();
    Json(rows)
}

#[derive(Deserialize)]
struct AddTagPackageReq {
    package_name: String,
    #[serde(default = "default_owner")]
    owner: String,
    #[serde(default)]
    blocked: bool,
}

async fn add_tag_package(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(tag): Path<String>,
    Json(req): Json<AddTagPackageReq>,
) -> Result<Json<TagPackageRecord>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if !state.tags.read().await.iter().any(|t| t.name == tag) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("tag '{tag}' not found") })),
        ));
    }
    if !state
        .packages
        .read()
        .await
        .iter()
        .any(|pkg| pkg.name == req.package_name)
    {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("package '{}' not found; create it first", req.package_name) })),
        ));
    }
    let rec = TagPackageRecord {
        tag_name: tag.clone(),
        package_name: req.package_name.clone(),
        owner: req.owner,
        blocked: req.blocked,
        added_at: Utc::now(),
    };
    let mut guard = state.tag_packages.write().await;
    guard.retain(|tp| !(tp.tag_name == tag && tp.package_name == req.package_name));
    guard.push(rec.clone());
    drop(guard);
    if let Some(db) = &state.db {
        let _ = db.upsert_tag_package(&rec).await;
    }
    state
        .record_audit(
            &p.subject,
            "add_tag_package",
            "tag_package",
            &format!("{tag}:{}", req.package_name),
        )
        .await;
    Ok(Json(rec))
}

#[derive(Deserialize)]
struct CreateTagReq {
    name: String,
    distro_profile_id: String,
    #[serde(default)]
    parent_tags: Vec<String>,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    description: String,
}

async fn create_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateTagReq>,
) -> Result<(StatusCode, Json<TagRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if req.name.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "tag name is required" })),
        ));
    }
    if !state
        .profiles
        .read()
        .await
        .iter()
        .any(|pr| pr.id == req.distro_profile_id)
    {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("distro profile '{}' not found", req.distro_profile_id) })),
        ));
    }
    let tag = {
        let mut tags = state.tags.write().await;
        if let Some(existing) = tags.iter_mut().find(|t| t.name == req.name) {
            existing.distro_profile_id = req.distro_profile_id;
            existing.parent_tags = req.parent_tags;
            existing.locked = req.locked;
            existing.description = req.description;
            existing.clone()
        } else {
            let t = TagRecord {
                id: Uuid::new_v4(),
                name: req.name,
                distro_profile_id: req.distro_profile_id,
                parent_tags: req.parent_tags,
                locked: req.locked,
                description: req.description,
                is_side_tag: false,
                base_tag: None,
                merged_at: None,
                archived: false,
            };
            tags.push(t.clone());
            t
        }
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_tag(&tag).await;
    }
    state
        .record_audit(&p.subject, "upsert_tag", "tag", &tag.name)
        .await;
    Ok((StatusCode::CREATED, Json(tag)))
}

#[derive(Deserialize)]
struct PromoteReq {
    build_id: Uuid,
}

async fn promote_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(dest_tag): Path<String>,
    Json(req): Json<PromoteReq>,
) -> Result<Json<BuildRecord>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let tag_exists = state.tags.read().await.iter().any(|t| t.name == dest_tag);
    if !tag_exists {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("tag '{dest_tag}' not found") })),
        ));
    }
    let snapshot = {
        let builds = state.builds.read().await;
        let Some(b) = builds.iter().find(|b| b.id == req.build_id) else {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "build not found" })),
            ));
        };
        if b.is_scratch {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "scratch builds cannot be promoted to release tags" })),
            ));
        }
        if b.state != BuildState::Succeeded {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "only succeeded builds can be promoted" })),
            ));
        }
        b.clone()
    };

    // If real signed artifacts exist, copy them into the promoted tag repo and re-index.
    let task = state
        .start_hub_task(
            "promote",
            "tagBuild",
            &p.subject,
            format!("{} → {dest_tag}", snapshot.nvr),
            snapshot.arches.first().map(String::as_str).unwrap_or("hub"),
            Some(snapshot.id),
            None,
            json!({
                "build_id": snapshot.id,
                "nvr": snapshot.nvr,
                "dest_tag": dest_tag,
            }),
        )
        .await;
    state
        .append_standalone_task_log(
            task.id,
            None,
            "promote",
            "system",
            format!("[promote] tagging {} into {dest_tag}", snapshot.nvr),
        )
        .await;

    let mut new_index_sha = None;
    if !snapshot.artifacts.is_empty()
        && let Some(profile_dto) = state
            .profiles
            .read()
            .await
            .iter()
            .find(|pr| pr.id == snapshot.distro_profile_id)
            .cloned()
    {
        let paths = stage_artifacts_for_signing(&state, snapshot.id, &snapshot.artifacts).await;
        if !paths.is_empty() {
            let repo_root = state
                .cfg
                .data_dir
                .join("repo")
                .join(&snapshot.distro_profile_id)
                .join(&dest_tag);
            let Some(arch) = snapshot
                .arches
                .first()
                .map(String::as_str)
                .or_else(|| snapshot.artifacts.first().map(|a| a.arch.as_str()))
                .or_else(|| profile_dto.arches.first().map(String::as_str))
            else {
                let msg = "cannot determine target architecture for promotion".to_string();
                state.fail_hub_task(task.id, msg.clone(), json!({})).await;
                return Err((StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))));
            };
            let repo_task = state
                .start_hub_task(
                    "repo",
                    "newRepo",
                    &p.subject,
                    format!("{}/{dest_tag} ({arch})", snapshot.distro_profile_id),
                    arch,
                    Some(snapshot.id),
                    Some(task.id),
                    json!({
                        "distro_profile_id": snapshot.distro_profile_id,
                        "tag": dest_tag,
                        "artifact_count": paths.len(),
                    }),
                )
                .await;
            let prefix = format!("repo/{}/{dest_tag}", snapshot.distro_profile_id);
            match publish_tag_repo_with_store(
                &state,
                &profile_dto,
                &paths,
                &repo_root,
                &prefix,
                arch,
                None,
            )
            .await
            {
                Ok(res) => {
                    let snap = crate::repo_snapshot::resolve_or_refresh_snapshot(
                        &state,
                        &profile_dto.profile,
                        &dest_tag,
                        arch,
                        false,
                        false,
                    )
                    .await;
                    state
                        .append_standalone_task_log(
                            repo_task.id,
                            None,
                            "repo",
                            "system",
                            format!(
                                "[repo] indexed {} artifact(s) into {dest_tag} (index_sha256={}, snapshot={})",
                                paths.len(),
                                &res.index_sha256[..res.index_sha256.len().min(16)],
                                snap.id
                            ),
                        )
                        .await;
                    state
                        .finish_hub_task(
                            repo_task.id,
                            json!({
                                "index_sha256": res.index_sha256,
                                "snapshot_id": snap.id,
                                "artifact_count": paths.len(),
                            }),
                        )
                        .await;
                    new_index_sha = Some(res.index_sha256);
                }
                Err(e) => {
                    let msg = format!("promote repo sign/index failed: {e}");
                    state
                        .append_standalone_task_log(
                            repo_task.id,
                            None,
                            "repo",
                            "stderr",
                            format!("[repo] ERROR: {msg}"),
                        )
                        .await;
                    state.fail_hub_task(repo_task.id, msg.clone(), json!({})).await;
                    state.fail_hub_task(task.id, msg.clone(), json!({})).await;
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": msg })),
                    ));
                }
            }
        }
    }

    let mut builds = state.builds.write().await;
    let build = builds
        .iter_mut()
        .find(|b| b.id == req.build_id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({ "error": "build not found" }))))?;
    if !build.tags.contains(&dest_tag) {
        build.tags.push(dest_tag.clone());
    }
    if let Some(sha) = new_index_sha.clone() {
        build.repo_index_sha256 = Some(sha);
    }
    let updated = build.clone();
    drop(builds);
    if let Some(db) = &state.db {
        let _ = db.upsert_build(&updated).await;
    }
    state
        .finish_hub_task(
            task.id,
            json!({
                "build_id": updated.id,
                "dest_tag": dest_tag,
                "repo_index_sha256": new_index_sha,
            }),
        )
        .await;
    state
        .record_audit(
            &p.subject,
            "promote_build",
            "tag",
            &format!("{dest_tag}:{}", updated.nvr),
        )
        .await;
    Ok(Json(updated))
}

async fn stage_artifacts_for_signing(
    state: &AppState,
    build_id: Uuid,
    artifacts: &[BuildArtifactDto],
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for a in artifacts {
        if !matches!(a.kind.as_str(), "pkg" | "debug" | "src") {
            continue;
        }
        let key = format!("build-artifacts/{build_id}/{}", a.filename);
        if let Some(local) = state.store.resolve_local_path(&key)
            && local.exists()
        {
            paths.push(local);
            continue;
        }
        if let Ok(bytes) = state.store.get_bytes(&key).await {
            let staged = state
                .cfg
                .data_dir
                .join("build-artifacts")
                .join(build_id.to_string())
                .join(&a.filename);
            if let Some(parent) = staged.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            if tokio::fs::write(&staged, bytes).await.is_ok() {
                paths.push(staged);
            }
        }
    }
    paths
}

async fn copy_signed_artifacts_to_store(
    state: &AppState,
    build_id: Uuid,
    repo_root: &StdPath,
    arch: &str,
    mark_signed: bool,
) {
    let artifacts_snap = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == build_id)
        .map(|b| b.artifacts.clone())
        .unwrap_or_default();

    let mut updates: Vec<(String, Option<String>, String, u64)> = Vec::new();
    for a in &artifacts_snap {
        if !matches!(a.kind.as_str(), "pkg" | "debug" | "src") {
            continue;
        }
        let candidates = [
            repo_root.join("SRPMS").join(&a.filename),
            repo_root.join("noarch").join(&a.filename),
            repo_root.join("Packages").join(&a.filename),
            repo_root.join(arch).join(&a.filename),
            repo_root.join(&a.filename),
        ];
        let Some(signed_path) = candidates.into_iter().find(|p| p.is_file()) else {
            continue;
        };
        let Ok(bytes) = tokio::fs::read(&signed_path).await else {
            continue;
        };
        let signed_sha = hex::encode(Sha256::digest(&bytes));
        let key = format!("build-artifacts/{build_id}/{}", a.filename);
        if state.store.put_bytes(&key, &bytes).await.is_ok() {
            let unsigned_sha = a.unsigned_sha256.clone().or_else(|| Some(a.sha256.clone()));
            updates.push((
                a.filename.clone(),
                unsigned_sha,
                signed_sha,
                bytes.len() as u64,
            ));
        }
    }

    if updates.is_empty() {
        return;
    }
    let mut builds = state.builds.write().await;
    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
        for (fname, unsigned_sha, signed_sha, size_bytes) in updates {
            if let Some(a) = b.artifacts.iter_mut().find(|a| a.filename == fname) {
                a.unsigned_sha256 = unsigned_sha;
                a.sha256 = signed_sha;
                a.size_bytes = size_bytes;
                if mark_signed {
                    a.signed = true;
                }
            }
        }
    }
}

fn is_repo_index_rel_path(rel: &str) -> bool {
    rel == "repodata"
        || rel.starts_with("repodata/")
        || rel == "APKINDEX.tar.gz"
        || rel.ends_with("/APKINDEX.tar.gz")
        || rel == "SHA256SUMS"
}

fn is_repo_index_manifest_rel_path(rel: &str) -> bool {
    rel == "repodata/repomd.xml"
        || rel == "APKINDEX.tar.gz"
        || rel.ends_with("/APKINDEX.tar.gz")
        || rel == "SHA256SUMS"
}

fn should_sync_repo_with_store(state: &AppState, prefix: &str) -> bool {
    state.cfg.s3.is_some() || state.store.resolve_local_path(prefix).is_none()
}

#[cfg(unix)]
fn set_repo_mode(path: &StdPath, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn set_repo_mode(_path: &StdPath, _mode: u32) {}

/// Hydrate existing package objects for a tag repository from remote object
/// storage (S3/MinIO) into local `repo_root` before running repo indexing.
///
/// This keeps stateless Hub deployments (ephemeral `data_dir`) and multi-replica
/// Hubs from overwriting `repodata/repomd.xml` or `APKINDEX.tar.gz` with only
/// the newly built/promoted package. Returns the set of pre-existing object keys
/// in remote storage so subsequent sync skips untouched package blobs.
async fn hydrate_repo_dir_from_store(
    state: &AppState,
    repo_root: &StdPath,
    prefix: &str,
) -> Result<HashSet<String>, String> {
    if !should_sync_repo_with_store(state, prefix) {
        return Ok(HashSet::new());
    }
    let clean_prefix = prefix.trim_end_matches('/');
    let list_prefix = format!("{clean_prefix}/");
    let keys = state
        .store
        .list_prefix(&list_prefix)
        .await
        .map_err(|e| format!("failed to list remote repo '{list_prefix}': {e}"))?;

    let mut existing_keys = HashSet::new();
    let mut downloaded_any = false;

    for key in keys {
        let Some(rel) = key.strip_prefix(&list_prefix) else {
            continue;
        };
        if rel.is_empty() || rel.ends_with('/') {
            continue;
        }
        let rel_path = StdPath::new(rel);
        if !rel_path
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            continue;
        }
        if is_repo_index_rel_path(rel) {
            continue;
        }
        existing_keys.insert(key.clone());

        let dest = repo_root.join(rel_path);
        if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
            continue;
        }
        let bytes = state
            .store
            .get_bytes(&key)
            .await
            .map_err(|e| format!("failed to hydrate remote repo object '{key}': {e}"))?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("failed to create repo dir '{}': {e}", parent.display()))?;
            set_repo_mode(parent, 0o777);
        }
        tokio::fs::write(&dest, &bytes)
            .await
            .map_err(|e| format!("failed to write hydrated object '{}': {e}", dest.display()))?;
        set_repo_mode(&dest, 0o666);
        downloaded_any = true;
    }

    if downloaded_any {
        set_repo_mode(repo_root, 0o777);
        let stale_repodata = repo_root.join("repodata");
        if tokio::fs::try_exists(&stale_repodata).await.unwrap_or(false) {
            let _ = tokio::fs::remove_dir_all(&stale_repodata).await;
        }
    }

    Ok(existing_keys)
}

async fn sync_repo_dir_to_store(
    state: &AppState,
    repo_root: &StdPath,
    prefix: &str,
    existing_keys: &HashSet<String>,
    updated_filenames: &[String],
) -> Result<(), String> {
    if !should_sync_repo_with_store(state, prefix) {
        return Ok(());
    }
    fn walk(base: &StdPath, dir: &StdPath, out: &mut Vec<(String, PathBuf)>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else if let Ok(rel) = p.strip_prefix(base) {
                    out.push((rel.to_string_lossy().replace('\\', "/"), p));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(repo_root, repo_root, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let updated_set: HashSet<&str> = updated_filenames.iter().map(String::as_str).collect();
    let clean_prefix = prefix.trim_end_matches('/');

    let mut first_pass = Vec::new();
    let mut manifest_pass = Vec::new();
    for (rel, path) in files {
        let key = format!("{clean_prefix}/{rel}");
        if is_repo_index_manifest_rel_path(&rel) {
            manifest_pass.push((key, path));
            continue;
        }
        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let should_upload = is_repo_index_rel_path(&rel)
            || !existing_keys.contains(&key)
            || updated_set.contains(fname);
        if should_upload {
            first_pass.push((key, path));
        }
    }

    for (key, path) in first_pass.into_iter().chain(manifest_pass.into_iter()) {
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|e| format!("failed to read repo file '{}': {e}", path.display()))?;
        state
            .store
            .put_bytes(&key, &bytes)
            .await
            .map_err(|e| format!("failed to upload repo object '{key}': {e}"))?;
    }
    Ok(())
}

/// Serialize hydrate -> sign/index -> optional signed-artifact store update ->
/// ordered store sync for a single `<distro>/<tag>` repository.
async fn publish_tag_repo_with_store(
    state: &AppState,
    profile_dto: &ProfileDto,
    files: &[PathBuf],
    repo_root: &StdPath,
    prefix: &str,
    arch: &str,
    signed_artifact_copy: Option<(Uuid, bool)>,
) -> Result<buildit_signer::SignedRepoResult, String> {
    let lock = state.repo_lock(prefix).await;
    let _guard = lock.lock().await;

    let existing_keys = hydrate_repo_dir_from_store(state, repo_root, prefix).await?;
    let res = sign_and_index_for_profile(state, profile_dto, files, repo_root, arch)
        .await
        .map_err(|e| e.to_string())?;
    if let Some((build_id, should_mark_signed)) = signed_artifact_copy {
        copy_signed_artifacts_to_store(state, build_id, repo_root, arch, should_mark_signed).await;
    }
    sync_repo_dir_to_store(state, repo_root, prefix, &existing_keys, &res.signed_files).await?;
    Ok(res)
}

async fn sign_and_index_for_profile(
    state: &AppState,
    profile_dto: &ProfileDto,
    files: &[PathBuf],
    repo_root: &StdPath,
    arch: &str,
) -> Result<buildit_signer::SignedRepoResult, buildit_signer::SignerError> {
    let run_cfg = SignerRunConfig::from(&state.cfg.signer);
    match profile_dto.profile.family {
        DistroFamily::Apk => {
            let apk_image = match state
                .cfg
                .signer
                .apk_image
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(img) => img.to_string(),
                None => {
                    let registry_prefix = format!("{}/", state.cfg.registry.trim_end_matches('/'));
                    let imgs = state.env_images.read().await;
                    let cached = imgs
                        .iter()
                        .filter(|i| {
                            i.distro_profile_id == profile_dto.id
                                && i.arch == arch
                                && i.oci_ref.starts_with(&registry_prefix)
                        })
                        .max_by_key(|i| {
                            (
                                i.layer_kind == buildit_core::EnvLayerKind::Base,
                                i.last_used_at,
                            )
                        })
                        .or_else(|| {
                            imgs.iter()
                                .filter(|i| {
                                    i.distro_profile_id == profile_dto.id && i.arch == arch
                                })
                                .max_by_key(|i| {
                                    (
                                        i.layer_kind == buildit_core::EnvLayerKind::Base,
                                        i.last_used_at,
                                    )
                                })
                        })
                        .map(|i| i.oci_ref.clone());
                    cached
                        .or_else(|| profile_dto.profile.buildroot.bootstrap_image.clone())
                        .or_else(|| {
                            profile_dto
                                .profile
                                .base_image_digest_for(arch)
                                .map(ToString::to_string)
                        })
                        .ok_or_else(|| {
                            buildit_signer::SignerError::SignFailed(
                                "no APK signer image configured (set signer.apk_image or profile buildroot image)".into(),
                            )
                        })?
                }
            };
            let key_mount = SecretMount {
                k8s_secret_name: state
                    .cfg
                    .signer
                    .abuild_secret_name
                    .clone()
                    .unwrap_or_default(),
                local_path: state
                    .cfg
                    .signer
                    .secrets_dir
                    .as_ref()
                    .map(|d| d.join("abuild")),
                container_path: "/keys".into(),
            };
            sign_and_index_apk_repo(
                state.runtime.as_ref(),
                &apk_image,
                key_mount,
                files,
                repo_root,
                arch,
                &run_cfg,
            )
            .await
        }
        DistroFamily::Rpm => {
            let rpm_image = state
                .cfg
                .signer
                .rpm_image
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    buildit_signer::SignerError::SignFailed(
                        "signer.rpm_image must be configured in hub YAML to sign RPM repositories"
                            .into(),
                    )
                })?;
            let key_mount = SecretMount {
                k8s_secret_name: state
                    .cfg
                    .signer
                    .gpg_secret_name
                    .clone()
                    .unwrap_or_default(),
                local_path: state
                    .cfg
                    .signer
                    .secrets_dir
                    .as_ref()
                    .map(|d| d.join("gpg")),
                container_path: "/gpgkeys".into(),
            };
            sign_and_index_rpm_repo(
                state.runtime.as_ref(),
                rpm_image,
                key_mount,
                files,
                repo_root,
                &profile_dto.profile.repo.index_cmd,
                &run_cfg,
            )
            .await
        }
        DistroFamily::Custom => {
            if profile_dto.profile.repo.sign_algo != SignAlgo::None {
                return Err(buildit_signer::SignerError::SignFailed(
                    "custom distro signing algorithm is not implemented; set repo.sign_algo: none"
                        .into(),
                ));
            }
            let indexer_image = profile_dto
                .profile
                .buildroot
                .bootstrap_image
                .clone()
                .or_else(|| {
                    profile_dto
                        .profile
                        .base_image_digest_for(arch)
                        .map(ToString::to_string)
                })
                .ok_or_else(|| {
                    buildit_signer::SignerError::IndexFailed(
                        "custom distro indexing requires buildroot.bootstrap_image or base_image_digests".into(),
                    )
                })?;
            index_custom_repo(
                state.runtime.as_ref(),
                &indexer_image,
                files,
                repo_root,
                &profile_dto.profile.repo.index_cmd,
                &run_cfg,
            )
            .await
        }
    }
}

async fn list_targets(State(state): State<AppState>) -> Json<Vec<TargetRecord>> {
    Json(state.targets.read().await.clone())
}

#[derive(Deserialize)]
struct CreateTargetReq {
    name: String,
    distro_profile_id: String,
    build_tag: String,
    dest_tag: String,
    enabled_arches: Vec<String>,
}

async fn create_target(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateTargetReq>,
) -> Result<(StatusCode, Json<TargetRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if req.name.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "target name is required" })),
        ));
    }
    let profile = state
        .profiles
        .read()
        .await
        .iter()
        .find(|pr| pr.id == req.distro_profile_id)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("distro profile '{}' not found", req.distro_profile_id) })),
            )
        })?;
    let enabled_arches = if req.enabled_arches.is_empty() {
        profile.arches
    } else {
        req.enabled_arches
    };
    let target = {
        let mut targets = state.targets.write().await;
        if let Some(existing) = targets.iter_mut().find(|t| t.name == req.name) {
            existing.distro_profile_id = req.distro_profile_id;
            existing.build_tag = req.build_tag;
            existing.dest_tag = req.dest_tag;
            existing.enabled_arches = enabled_arches;
            existing.clone()
        } else {
            let tg = TargetRecord {
                id: Uuid::new_v4(),
                name: req.name,
                distro_profile_id: req.distro_profile_id,
                build_tag: req.build_tag,
                dest_tag: req.dest_tag,
                enabled_arches,
            };
            targets.push(tg.clone());
            tg
        }
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_target(&target).await;
    }
    state
        .record_audit(&p.subject, "upsert_target", "target", &target.name)
        .await;
    Ok((StatusCode::CREATED, Json(target)))
}

#[derive(Deserialize, Default)]
struct BuildFilter {
    distro: Option<String>,
    target: Option<String>,
    arch: Option<String>,
    state: Option<String>,
    scratch: Option<bool>,
    tag: Option<String>,
    package: Option<String>,
}

async fn list_builds(
    State(state): State<AppState>,
    Query(filter): Query<BuildFilter>,
) -> Json<Vec<BuildRecord>> {
    let mut rows = state.builds.read().await.clone();
    rows.retain(|b| {
        filter.distro.as_ref().is_none_or(|d| &b.distro_profile_id == d)
            && filter.target.as_ref().is_none_or(|t| &b.target_name == t)
            && filter.arch.as_ref().is_none_or(|a| b.arches.contains(a))
            && filter.state.as_ref().is_none_or(|s| b.state.as_str() == s)
            && filter.scratch.is_none_or(|s| b.is_scratch == s)
            && filter
                .tag
                .as_ref()
                .is_none_or(|tg| b.tags.iter().any(|t| t == tg))
            && filter
                .package
                .as_ref()
                .is_none_or(|pkg| &b.package_name == pkg)
    });
    rows.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Json(rows)
}

#[derive(Deserialize)]
struct SubmitBuildReq {
    target_name: String,
    package_name: String,
    nvr: String,
    source_uri: String,
    #[serde(default)]
    source_ref: String,
    #[serde(default)]
    arches: Vec<String>,
    #[serde(default)]
    build_deps: Vec<String>,
    #[serde(default)]
    is_scratch: bool,
    #[serde(default)]
    compile_cache_mode: CompileCacheMode,
    #[serde(default)]
    source_prep: Option<SourcePrepOverride>,
}

struct EnqueueBuildParams {
    target_name: String,
    package_name: String,
    nvr: String,
    source_type: SourceType,
    source_uri: String,
    source_ref: String,
    source_commit: Option<String>,
    arches: Vec<String>,
    build_deps: Vec<String>,
    is_scratch: bool,
    compile_cache_mode: CompileCacheMode,
    source_prep: Option<SourcePrepOverride>,
    pinned_env: Option<PinnedEnvSnapshot>,
    skip_prep: bool,
    actor: String,
}

async fn enqueue_build(
    state: AppState,
    params: EnqueueBuildParams,
) -> Result<BuildRecord, (StatusCode, Json<serde_json::Value>)> {
    let EnqueueBuildParams {
        target_name,
        package_name,
        nvr,
        source_type,
        source_uri,
        source_ref,
        source_commit,
        arches,
        build_deps,
        is_scratch,
        compile_cache_mode,
        source_prep,
        pinned_env,
        skip_prep,
        actor,
    } = params;

    let target = state
        .targets
        .read()
        .await
        .iter()
        .find(|t| t.name == target_name)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("target '{target_name}' not found") })),
            )
        })?;

    // Koji immutability rule: formal NVR cannot be overwritten once succeeded.
    if !is_scratch {
        let duplicate = state.builds.read().await.iter().any(|b| {
            !b.is_scratch
                && b.distro_profile_id == target.distro_profile_id
                && b.nvr == nvr
                && b.state == BuildState::Succeeded
        });
        if duplicate {
            return Err((
                StatusCode::CONFLICT,
                Json(json!({
                    "error": format!("formal build '{nvr}' already succeeded for {}; bump release or use scratch build", target.distro_profile_id)
                })),
            ));
        }
    }

    let profile_dto = state
        .profiles
        .read()
        .await
        .iter()
        .find(|p| p.id == target.distro_profile_id)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "distro profile not found" })),
            )
        })?;

    let chosen_arches = if arches.is_empty() {
        let default_arch = target
            .enabled_arches
            .first()
            .or_else(|| profile_dto.arches.first())
            .cloned()
            .ok_or_else(|| {
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": format!(
                            "no architectures configured for target '{}' or profile '{}'",
                            target.name, profile_dto.id
                        )
                    })),
                )
            })?;
        vec![default_arch]
    } else {
        arches
    };
    let primary_arch = chosen_arches[0].clone();

    // Koji-style package registration & tag block check.
    if !is_scratch {
        let blocked = state.tag_packages.read().await.iter().any(|tp| {
            tp.package_name == package_name
                && tp.blocked
                && (tp.tag_name == target.dest_tag || tp.tag_name == target.build_tag)
        });
        if blocked {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!("package '{package_name}' is blocked in target '{}'", target.name)
                })),
            ));
        }
    }
    let package_id = {
        let mut pkgs = state.packages.write().await;
        if let Some(existing) = pkgs.iter().find(|p| p.name == package_name) {
            Some(existing.id)
        } else {
            let new_pkg = PackageRecord {
                id: Uuid::new_v4(),
                name: package_name.clone(),
                description: String::new(),
                upstream_repo_url: source_uri.clone(),
                default_ref: if source_ref.is_empty() {
                    "main".into()
                } else {
                    source_ref.clone()
                },
                owner: actor.clone(),
                source_prep: BTreeMap::new(),
                created_at: Utc::now(),
            };
            let id = new_pkg.id;
            let to_save = new_pkg.clone();
            pkgs.push(new_pkg);
            drop(pkgs);
            if let Some(db) = &state.db {
                let _ = db
                    .upsert_package(
                        to_save.id,
                        &to_save.name,
                        &to_save.description,
                        &to_save.upstream_repo_url,
                        &to_save.default_ref,
                        &to_save.owner,
                        &to_save.source_prep,
                    )
                    .await;
            }
            Some(id)
        }
    };

    let build_id = Uuid::new_v4();
    let (tx, _) = broadcast::channel(256);
    state.log_channels.write().await.insert(build_id, tx);

    let rec = BuildRecord {
        id: build_id,
        package_id,
        target_name: target.name.clone(),
        distro_profile_id: target.distro_profile_id.clone(),
        package_name: package_name.clone(),
        nvr: nvr.clone(),
        is_scratch,
        source_type,
        source_uri: source_uri.clone(),
        source_ref: source_ref.clone(),
        source_commit: source_commit.clone(),
        arches: chosen_arches.clone(),
        tags: vec![],
        state: BuildState::Queued,
        env_key: None,
        env_cache_hit: None,
        base_cache_hit: None,
        error_summary: None,
        manifest: None,
        artifacts: vec![],
        repo_index_sha256: None,
        base_dockerfile: None,
        buildroot_dockerfile: None,
        compile_cache_mode,
        created_by: actor.clone(),
        created_at: Utc::now(),
        finished_at: None,
    };

    state.builds.write().await.push(rec.clone());
    if let Some(db) = &state.db {
        let _ = db.upsert_build(&rec).await;
    }
    state
        .record_audit(&actor, "submit_build", "build", &format!("{build_id}:{nvr}"))
        .await;

    // Enqueue real task for buildit-worker agent.
    let task_now = Utc::now();
    let task = BuildTaskRecord {
        id: Uuid::new_v4(),
        build_id: Some(build_id),
        parent_task_id: None,
        kind: "build".into(),
        method: if is_scratch {
            "buildScratch".into()
        } else {
            "buildArch".into()
        },
        owner: actor.clone(),
        label: format!("{nvr} ({primary_arch})"),
        stage: Some("queued".into()),
        arch: primary_arch.clone(),
        state: "queued".into(),
        worker_id: None,
        lease_expires_at: None,
        payload_json: json!({
            "build_id": build_id,
            "package_name": package_name,
            "nvr": nvr,
            "target_name": target_name,
            "distro_profile_id": profile_dto.id,
            "arch": primary_arch,
            "is_scratch": is_scratch,
        }),
        result_json: json!({}),
        error_message: None,
        created_at: task_now,
        started_at: None,
        finished_at: None,
        extra_deps: build_deps.clone(),
        source_prep,
        pinned_env,
        skip_prep,
    };
    state.tasks.write().await.push(task.clone());
    if let Some(db) = &state.db {
        let _ = db.upsert_task(&task).await;
    }

    if state.cfg.real_workers {
        state
            .append_log(
                build_id,
                "queued",
                "system",
                format!("[hub] queued real build task for arch={primary_arch}; awaiting buildit-worker lease"),
            )
            .await;
        return Ok(rec);
    }

    // Fallback planner mode (only when BUILDIT_REAL_WORKERS=0).
    let state_bg = state.clone();
    tokio::spawn(async move {
        let driver = driver_for_family(profile_dto.profile.family);
        let snap = format!("snap-{}-0001", profile_dto.id);
        let base_spec = BaseEnvCacheSpec::from_profile(
            &profile_dto.profile,
            &primary_arch,
            &snap,
            driver.driver_version(),
        );
        let base_key = base_spec.compute_key();
        let env_spec = EnvCacheSpec::from_base_and_deps(&base_spec, &build_deps, Default::default());
        let env_key = env_spec.compute_key();
        let base_ref = format_oci_ref(
            &state_bg.cfg.registry,
            &profile_dto.id,
            &primary_arch,
            &format!("base-{}", &base_key[..16]),
        );
        let buildroot_ref =
            format_oci_ref(&state_bg.cfg.registry, &profile_dto.id, &primary_arch, &env_key[..16]);
        let base_df = driver.render_base_dockerfile(&base_spec, &profile_dto.profile).ok();
        let buildroot_df = driver
            .render_buildroot_dockerfile(&base_ref, &env_spec, &profile_dto.profile)
            .ok();

        tokio::time::sleep(Duration::from_millis(200)).await;
        let manifest = BuildManifest {
            schema_version: ENV_KEY_SCHEMA_VERSION,
            distro_profile_id: profile_dto.id.clone(),
            arch: primary_arch.clone(),
            buildroot_mode: profile_dto.profile.buildroot.mode,
            base_env_key: base_key,
            env_key: env_key.clone(),
            env_image_ref: buildroot_ref,
            env_image_digest: None,
            base_image_size_bytes: None,
            env_image_size_bytes: None,
            env_cache_hit: false,
            base_cache_hit: false,
            base_repo_snapshot_id: snap.clone(),
            repo_snapshot_id: snap,
            internal_repos: Vec::new(),
            source_uri,
            source_ref,
            source_commit,
            source_sha256: None,
            source_date_epoch: None,
            resolved_build_deps: env_spec.sorted_build_deps,
            base_installed_packages: Vec::new(),
            installed_packages: Vec::new(),
            network_isolated: true,
            compile_cache_mode,
            built_at: Utc::now(),
        };
        let mut builds = state_bg.builds.write().await;
        if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
            b.state = BuildState::Succeeded;
            b.env_key = Some(env_key);
            b.manifest = Some(manifest);
            b.base_dockerfile = base_df;
            b.buildroot_dockerfile = buildroot_df;
            b.finished_at = Some(Utc::now());
        }
    });

    Ok(rec)
}

async fn submit_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SubmitBuildReq>,
) -> Result<(StatusCode, Json<BuildRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let rec = enqueue_build(
        state,
        EnqueueBuildParams {
            target_name: req.target_name,
            package_name: req.package_name,
            nvr: req.nvr,
            source_type: SourceType::Git,
            source_uri: req.source_uri,
            source_ref: req.source_ref,
            source_commit: None,
            arches: req.arches,
            build_deps: req.build_deps,
            is_scratch: req.is_scratch,
            compile_cache_mode: req.compile_cache_mode,
            source_prep: req.source_prep,
            pinned_env: None,
            skip_prep: false,
            actor: p.subject,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(rec)))
}

fn multipart_error_response(err: MultipartError) -> (StatusCode, Json<serde_json::Value>) {
    (err.status(), Json(json!({ "error": err.body_text() })))
}

async fn upload_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<BuildRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let mut target_name = String::new();
    let mut package_name = String::new();
    let mut nvr = String::new();
    let mut is_scratch = false;
    let mut saved_key = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(multipart_error_response)?
    {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "target_name" => {
                target_name = field.text().await.map_err(multipart_error_response)?;
            }
            "package_name" => {
                package_name = field.text().await.map_err(multipart_error_response)?;
            }
            "nvr" => {
                nvr = field.text().await.map_err(multipart_error_response)?;
            }
            "is_scratch" => {
                is_scratch = field.text().await.map_err(multipart_error_response)? == "true";
            }
            "file" => {
                let filename = field
                    .file_name()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "source.tar.gz".into());
                let safe_name: String = filename
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                    .collect();
                let bytes = field.bytes().await.map_err(multipart_error_response)?;
                let key = format!("uploads/{}-{}", Uuid::new_v4(), safe_name);
                state.store.put_bytes(&key, &bytes).await.map_err(|e| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": e.to_string() })),
                    )
                })?;
                saved_key = Some(key);
            }
            _ => {}
        }
    }

    let key = saved_key.ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing uploaded 'file' field" })),
        )
    })?;
    if target_name.is_empty() || package_name.is_empty() || nvr.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "target_name, package_name, and nvr are required" })),
        ));
    }
    let rec = enqueue_build(
        state,
        EnqueueBuildParams {
            target_name,
            package_name,
            nvr,
            source_type: SourceType::Upload,
            source_uri: format!("store://{key}"),
            source_ref: "upload".into(),
            source_commit: None,
            arches: vec![],
            build_deps: vec![],
            is_scratch,
            compile_cache_mode: CompileCacheMode::Strict,
            source_prep: None,
            pinned_env: None,
            skip_prep: false,
            actor: p.subject,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(rec)))
}

async fn get_build(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<BuildRecord>, StatusCode> {
    state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn cancel_build(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<BuildRecord>, StatusCode> {
    let mut builds = state.builds.write().await;
    let b = builds.iter_mut().find(|b| b.id == id).ok_or(StatusCode::NOT_FOUND)?;
    if !b.state.is_terminal() {
        b.state = BuildState::Canceled;
        b.finished_at = Some(Utc::now());
    }
    let out = b.clone();
    drop(builds);
    if let Some(db) = &state.db {
        let _ = db.upsert_build(&out).await;
    }
    let canceled_tasks: Vec<BuildTaskRecord> = {
        let now = Utc::now();
        let mut tasks = state.tasks.write().await;
        let mut changed = Vec::new();
        for t in tasks
            .iter_mut()
            .filter(|t| t.build_id == Some(id) && !t.is_terminal())
        {
            t.state = "canceled".into();
            t.stage = Some("canceled".into());
            t.finished_at = Some(now);
            changed.push(t.clone());
        }
        changed
    };
    if let Some(db) = &state.db {
        for t in &canceled_tasks {
            let _ = db.upsert_task(t).await;
        }
    }
    emit_webhook_commit_status(
        state.clone(),
        &out,
        CommitStatusState::Canceled,
        format!("Build {} canceled", out.nvr),
    )
    .await;
    Ok(Json(out))
}

async fn rebuild_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<BuildRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let orig = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == id)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({ "error": "build not found" }))))?;
    let deps = orig
        .manifest
        .as_ref()
        .map(|m| m.resolved_build_deps.clone())
        .unwrap_or_default();
    let rec = enqueue_build(
        state,
        EnqueueBuildParams {
            target_name: orig.target_name,
            package_name: orig.package_name,
            nvr: format!("{}.rebuild", orig.nvr),
            source_type: SourceType::Rebuild,
            source_uri: orig.source_uri,
            source_ref: orig.source_ref,
            source_commit: orig.source_commit,
            arches: orig.arches,
            build_deps: deps,
            is_scratch: true,
            compile_cache_mode: CompileCacheMode::Strict,
            source_prep: None,
            pinned_env: None,
            skip_prep: false,
            actor: p.subject,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(rec)))
}

async fn get_build_logs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Json<Vec<buildit_core::LogEntry>> {
    Json(state.load_or_get_build_logs(id).await)
}

async fn stream_build_logs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let existing = state.load_or_get_build_logs(id).await;
    let is_terminal = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == id)
        .map(|b| b.state.is_terminal())
        .unwrap_or(false);
    let rx = {
        let mut chans = state.log_channels.write().await;
        chans
            .entry(id)
            .or_insert_with(|| broadcast::channel(256).0)
            .subscribe()
    };

    let history = stream::iter(existing.into_iter().map(|entry| {
        let data = serde_json::to_string(&entry).unwrap_or_default();
        Ok(Event::default().data(data))
    }));
    let live: futures_util::stream::BoxStream<'static, Result<Event, Infallible>> = if is_terminal {
        Box::pin(stream::once(async {
            Ok(Event::default().event("done").data("complete"))
        }))
    } else {
        Box::pin(BroadcastStream::new(rx).filter_map(|item| match item {
            Ok(entry) => {
                let data = serde_json::to_string(&entry).unwrap_or_default();
                Some(Ok(Event::default().data(data)))
            }
            Err(_) => None,
        }))
    };

    Sse::new(history.chain(live)).keep_alive(KeepAlive::default())
}

fn classify_artifact_kind_hub(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.contains("-debuginfo")
        || lower.contains("-debugsource")
        || lower.contains("-dbg-")
        || lower.contains("-dbg.")
    {
        "debug"
    } else if lower.ends_with(".src.rpm")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tgz")
    {
        "src"
    } else if lower.ends_with(".json") {
        "manifest"
    } else if lower.ends_with(".log") {
        "log"
    } else {
        "pkg"
    }
}

#[derive(Deserialize, Default)]
struct SbomQuery {
    format: Option<String>,
}

async fn get_build_sbom(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<SbomQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let build = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    let family = state
        .profiles
        .read()
        .await
        .iter()
        .find(|p| p.id == build.distro_profile_id)
        .map(|p| p.family);
    let public_base = state.cfg.public_base_url.as_deref();
    let fmt = q.format.as_deref().unwrap_or("spdx");
    let doc = if fmt.eq_ignore_ascii_case("cyclonedx") || fmt.eq_ignore_ascii_case("cdx") {
        generate_cyclonedx_sbom(&build, family)
    } else {
        generate_spdx_sbom(&build, family, public_base)
    };
    Ok(Json(doc))
}

async fn get_build_provenance(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let build = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(generate_slsa_provenance(
        &build,
        state.cfg.public_base_url.as_deref(),
    )))
}

#[derive(Deserialize, Default)]
struct VerifyReproReq {
    compare_build_id: Option<Uuid>,
}

async fn verify_build_repro(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Option<Json<VerifyReproReq>>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let orig = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == id)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({ "error": "build not found" }))))?;

    if let Some(cmp_id) = body.and_then(|b| b.0.compare_build_id) {
        let other = state
            .builds
            .read()
            .await
            .iter()
            .find(|b| b.id == cmp_id)
            .cloned()
            .ok_or_else(|| {
                (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "comparison build not found" })),
                )
            })?;
        let report = compare_builds(&orig, &other, state.store.as_ref()).await;
        state.repro_reports.write().await.push(report.clone());
        if let Some(db) = &state.db {
            let _ = db.upsert_repro_report(&report).await;
        }
        return Ok((StatusCode::OK, Json(json!({ "report": report }))));
    }

    // Trigger a scratch verification rebuild pinned to the original build's
    // resolved commit and repository snapshot, and link it to the original build.
    let deps = orig
        .manifest
        .as_ref()
        .map(|m| m.resolved_build_deps.clone())
        .unwrap_or_default();
    let pinned_env = orig.manifest.as_ref().map(|m| PinnedEnvSnapshot {
        base_repo_snapshot_id: m.base_repo_snapshot_id.clone(),
        repo_snapshot_id: m.repo_snapshot_id.clone(),
        internal_repos: m.internal_repos.clone(),
        source_date_epoch: m.source_date_epoch,
    });
    let frozen_src = orig
        .artifacts
        .iter()
        .find(|a| a.kind == "src" && a.filename.to_ascii_lowercase().ends_with(".src.rpm"))
        .or_else(|| orig.artifacts.iter().find(|a| a.kind == "src_bundle"));
    let (repro_source_uri, repro_source_ref, repro_skip_prep) = if let Some(src_art) = frozen_src {
        (
            format!("store://build-artifacts/{}/{}", orig.id, src_art.filename),
            orig.source_commit.clone().unwrap_or(orig.source_ref),
            true,
        )
    } else {
        (
            orig.source_uri,
            orig.source_commit.clone().unwrap_or(orig.source_ref),
            false,
        )
    };
    let rebuild = enqueue_build(
        state.clone(),
        EnqueueBuildParams {
            target_name: orig.target_name,
            package_name: orig.package_name,
            nvr: format!("{}.repro", orig.nvr),
            source_type: SourceType::Rebuild,
            source_uri: repro_source_uri,
            source_ref: repro_source_ref,
            source_commit: orig.source_commit,
            arches: orig.arches,
            build_deps: deps,
            is_scratch: true,
            compile_cache_mode: CompileCacheMode::Strict,
            source_prep: None,
            pinned_env,
            skip_prep: repro_skip_prep,
            actor: p.subject,
        },
    )
    .await?;
    state
        .pending_repro_checks
        .write()
        .await
        .insert(rebuild.id, orig.id);
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "status": "scheduled",
            "build_id": orig.id,
            "rebuild_id": rebuild.id,
        })),
    ))
}

async fn list_build_repro_reports(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Json<Vec<ReproReport>> {
    let rows = state
        .repro_reports
        .read()
        .await
        .iter()
        .filter(|r| r.build_id == id || r.rebuild_id == Some(id))
        .cloned()
        .collect();
    Json(rows)
}

async fn list_env_images(State(state): State<AppState>) -> Json<Vec<EnvImageRecord>> {
    Json(state.env_images.read().await.clone())
}

#[derive(Deserialize)]
struct PinReq {
    pinned: bool,
}

async fn toggle_pin_env_image(
    State(state): State<AppState>,
    Path(env_key): Path<String>,
    Json(req): Json<PinReq>,
) -> Result<Json<EnvImageRecord>, StatusCode> {
    let mut envs = state.env_images.write().await;
    let img = envs
        .iter_mut()
        .find(|e| e.env_key == env_key)
        .ok_or(StatusCode::NOT_FOUND)?;
    img.pinned = req.pinned;
    let out = img.clone();
    drop(envs);
    if let Some(db) = &state.db {
        let _ = db.upsert_env_image(&out).await;
    }
    Ok(Json(out))
}

#[derive(Deserialize, Default)]
struct GcReq {
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    max_age_hours: Option<u64>,
    #[serde(default)]
    max_total_bytes: Option<u64>,
}

async fn gc_env_images(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<GcReq>,
) -> Json<serde_json::Value> {
    let owner = state
        .auth
        .authenticate(&headers)
        .await
        .ok()
        .flatten()
        .map(|p| p.subject)
        .unwrap_or_else(|| "system".into());
    let task = state
        .start_hub_task(
            "env_gc",
            "gcEnv",
            &owner,
            if req.dry_run {
                "env image GC (dry-run)".into()
            } else {
                "env image GC".into()
            },
            "hub",
            None,
            None,
            json!({
                "dry_run": req.dry_run,
                "max_age_hours": req.max_age_hours,
                "max_total_bytes": req.max_total_bytes,
            }),
        )
        .await;
    let mut envs = state.env_images.write().await;
    let plan = plan_env_image_gc(&envs, Utc::now(), req.max_age_hours, req.max_total_bytes);
    if !req.dry_run {
        envs.retain(|e| !plan.evict_keys.contains(&e.env_key));
    }
    drop(envs);
    if !req.dry_run
        && let Some(db) = &state.db
    {
        for k in &plan.evict_keys {
            let _ = db.delete_env_image(k).await;
        }
    }
    let res = json!({
        "dry_run": req.dry_run,
        "reclaimable_count": plan.evict_keys.len(),
        "reclaimable_bytes": plan.reclaimable_bytes,
        "retained_count": plan.retained_count,
        "keys": plan.evict_keys,
    });
    state
        .append_standalone_task_log(
            task.id,
            None,
            "gc",
            "system",
            format!(
                "[gc] dry_run={} reclaimable={} retained={}",
                req.dry_run, plan.evict_keys.len(), plan.retained_count
            ),
        )
        .await;
    state.finish_hub_task(task.id, res.clone()).await;
    Json(res)
}

#[derive(Deserialize, Default)]
struct WarmEnvReq {
    distro_profile_id: Option<String>,
    arch: Option<String>,
}

async fn warm_env_images(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<WarmEnvReq>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let req = body.map(|b| b.0).unwrap_or_default();
    let warm_label = match (&req.distro_profile_id, &req.arch) {
        (Some(d), Some(a)) => format!("{d} ({a})"),
        (Some(d), None) => d.clone(),
        (None, Some(a)) => format!("all profiles ({a})"),
        (None, None) => "all profiles".into(),
    };
    let warm_task = state
        .start_hub_task(
            "env_warm",
            "warmEnv",
            &p.subject,
            warm_label,
            req.arch.as_deref().unwrap_or("hub"),
            None,
            None,
            json!({
                "distro_profile_id": req.distro_profile_id,
                "arch": req.arch,
            }),
        )
        .await;
    let profiles = state.profiles.read().await.clone();
    let mut warmed = Vec::new();
    for pdto in profiles {
        if let Some(ref filter_distro) = req.distro_profile_id
            && &pdto.id != filter_distro
        {
            continue;
        }
        let driver = driver_for_family(pdto.profile.family);
        let default_build_tag = state
            .targets
            .read()
            .await
            .iter()
            .find(|t| t.distro_profile_id == pdto.id)
            .map(|t| t.build_tag.clone())
            .unwrap_or_else(|| format!("{}-build", pdto.id));
        for arch in &pdto.arches {
            if let Some(ref filter_arch) = req.arch
                && arch != filter_arch
            {
                continue;
            }
            let snap_rec = crate::repo_snapshot::resolve_or_refresh_snapshot(
                &state,
                &pdto.profile,
                &default_build_tag,
                arch,
                false,
                false,
            )
            .await;
            let snap = snap_rec.base_snapshot_id.clone();
            let base_spec =
                BaseEnvCacheSpec::from_profile(&pdto.profile, arch, &snap, driver.driver_version());
            let base_key = base_spec.compute_key();
            let base_ref = format_oci_ref(
                &state.cfg.registry,
                &pdto.id,
                arch,
                &format!("base-{}", &base_key[..16]),
            );
            let probed_size = state
                .oci
                .manifest_size_bytes(&base_ref, buildit_storage::oci_platform_for_arch(arch))
                .await
                .ok()
                .flatten()
                .unwrap_or(0);
            let now = Utc::now();
            let record = {
                let mut envs = state.env_images.write().await;
                if let Some(existing) = envs.iter_mut().find(|e| e.env_key == base_key) {
                    if existing.size_bytes == 0 && probed_size > 0 {
                        existing.size_bytes = probed_size;
                    }
                    existing.last_used_at = now;
                    existing.clone()
                } else {
                    let rec = EnvImageRecord {
                        env_key: base_key.clone(),
                        layer_kind: EnvLayerKind::Base,
                        parent_env_key: None,
                        distro_profile_id: pdto.id.clone(),
                        arch: arch.clone(),
                        buildroot_mode: pdto.profile.buildroot.mode,
                        repo_snapshot_id: Some(snap.clone()),
                        oci_ref: base_ref.clone(),
                        oci_digest: None,
                        deps: pdto.profile.buildroot.base_packages.clone(),
                        installed_packages: Vec::new(),
                        size_bytes: probed_size,
                        hit_count: 0,
                        pinned: false,
                        last_used_at: now,
                        created_at: now,
                    };
                    envs.push(rec.clone());
                    rec
                }
            };
            if let Some(db) = &state.db {
                let _ = db.upsert_env_image(&record).await;
            }
            warmed.push(json!({
                "distro_profile_id": pdto.id,
                "arch": arch,
                "base_env_key": base_key,
                "oci_ref": base_ref,
            }));
            state
                .append_standalone_task_log(
                    warm_task.id,
                    None,
                    "warm",
                    "system",
                    format!(
                        "[warm] profile={} arch={} env_key={}",
                        pdto.id,
                        arch,
                        &base_key[..base_key.len().min(16)]
                    ),
                )
                .await;
        }
    }
    state
        .finish_hub_task(
            warm_task.id,
            json!({
                "warmed_count": warmed.len(),
                "warmed": warmed,
            }),
        )
        .await;
    state
        .record_audit(&p.subject, "warm_env_images", "env_cache", &warmed.len().to_string())
        .await;
    Ok(Json(json!({ "warmed": warmed })))
}

async fn get_build_diagnostics(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<BuildDiagnostics>, StatusCode> {
    let builds = state.builds.read().await.clone();
    let build = builds
        .iter()
        .find(|b| b.id == id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    let logs = state.logs.read().await.get(&id).cloned().unwrap_or_default();
    Ok(Json(analyze_build_diagnostics(&build, &builds, &logs)))
}

async fn list_keys(State(state): State<AppState>) -> Json<Vec<buildit_signer::PublicKeyMeta>> {
    Json(state.keys.read().await.clone())
}

async fn export_public_key(
    State(state): State<AppState>,
    Path(key_file): Path<String>,
) -> Result<Response, StatusCode> {
    let key_id = key_file.strip_suffix(".pub").unwrap_or(&key_file);
    let key = state
        .keys
        .read()
        .await
        .iter()
        .find(|k| k.id == key_id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((
        StatusCode::OK,
        [(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        key.public_key_pem,
    )
        .into_response())
}

async fn list_audit_logs(State(state): State<AppState>) -> Json<Vec<crate::state::AuditLogEntry>> {
    let mut logs = state.audit_logs.read().await.clone();
    logs.reverse();
    Json(logs)
}

async fn list_workers(State(state): State<AppState>) -> Json<Vec<WorkerRecord>> {
    let now = Utc::now();
    let stale_after = state.cfg.worker_stale_after_secs;
    let mut workers: Vec<WorkerRecord> = state
        .workers
        .read()
        .await
        .iter()
        .map(|w| w.with_effective_status(now, stale_after))
        .collect();
    workers.sort_by(|a, b| {
        let a_online = a.status == "online";
        let b_online = b.status == "online";
        b_online
            .cmp(&a_online)
            .then_with(|| b.last_heartbeat_at.cmp(&a.last_heartbeat_at))
    });
    Json(workers)
}

async fn delete_worker(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let removed_name = {
        let mut workers = state.workers.write().await;
        let idx = workers.iter().position(|w| w.id == id);
        idx.map(|i| workers.remove(i).name)
    };
    let Some(name) = removed_name else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("worker '{id}' not found") })),
        ));
    };
    if let Some(db) = &state.db {
        let _ = db.delete_worker(id).await;
    }
    state
        .record_audit(&p.subject, "delete_worker", "worker", &name)
        .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RegisterWorkerReq {
    name: String,
    arch: String,
    runtime_kind: String,
    #[serde(default = "default_one")]
    concurrency: u32,
}
fn default_one() -> u32 {
    1
}

async fn register_worker(
    State(state): State<AppState>,
    Json(req): Json<RegisterWorkerReq>,
) -> Json<WorkerRecord> {
    let mut workers = state.workers.write().await;
    let rec = if let Some(existing) = workers.iter_mut().find(|w| w.name == req.name) {
        existing.arch = req.arch.clone();
        existing.runtime_kind = req.runtime_kind.clone();
        existing.concurrency = req.concurrency;
        existing.status = "online".into();
        existing.last_heartbeat_at = Utc::now();
        existing.clone()
    } else {
        let r = WorkerRecord {
            id: Uuid::new_v4(),
            name: req.name.clone(),
            arch: req.arch.clone(),
            runtime_kind: req.runtime_kind.clone(),
            concurrency: req.concurrency,
            active_tasks: 0,
            status: "online".into(),
            last_heartbeat_at: Utc::now(),
        };
        workers.push(r.clone());
        r
    };
    drop(workers);

    if let Some(db) = &state.db {
        let _ = db
            .upsert_worker(rec.id, &rec.name, &rec.arch, &rec.runtime_kind, rec.concurrency as i32)
            .await;
    }
    Json(rec)
}

async fn worker_heartbeat(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, StatusCode> {
    let mut workers = state.workers.write().await;
    let w = workers.iter_mut().find(|w| w.id == id).ok_or(StatusCode::NOT_FOUND)?;
    w.status = "online".into();
    w.last_heartbeat_at = Utc::now();
    drop(workers);
    if let Some(db) = &state.db {
        let _ = db.heartbeat_worker(id).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct LeaseReq {
    arch: String,
}

async fn lease_task(
    State(state): State<AppState>,
    Path(worker_id): Path<Uuid>,
    Json(req): Json<LeaseReq>,
) -> Response {
    let now = Utc::now();
    let leased = {
        let mut tasks = state.tasks.write().await;
        // Requeue expired worker build leases before assigning next task.
        for t in tasks.iter_mut() {
            if t.is_worker_build_task()
                && matches!(t.state.as_str(), "leased" | "running")
                && t.lease_expires_at.is_some_and(|exp| exp < now)
            {
                t.state = "queued".into();
                t.stage = Some("queued".into());
                t.worker_id = None;
                t.lease_expires_at = None;
            }
        }
        let Some(task) = tasks
            .iter_mut()
            .find(|t| t.is_worker_build_task() && t.state == "queued" && t.arch == req.arch)
        else {
            return StatusCode::NO_CONTENT.into_response();
        };
        task.state = "leased".into();
        task.stage = Some("preparing".into());
        task.worker_id = Some(worker_id);
        task.started_at = Some(now);
        task.lease_expires_at =
            Some(now + chrono::Duration::seconds(state.cfg.task_lease_secs as i64));
        task.clone()
    };

    let Some(leased_build_id) = leased.build_id else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let build = {
        let mut builds = state.builds.write().await;
        let Some(b) = builds.iter_mut().find(|b| b.id == leased_build_id) else {
            return StatusCode::NO_CONTENT.into_response();
        };
        b.state = BuildState::Preparing;
        b.clone()
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_task(&leased).await;
        let _ = db.upsert_build(&build).await;
    }

    let pdto = state
        .profiles
        .read()
        .await
        .iter()
        .find(|p| p.id == build.distro_profile_id)
        .cloned();
    let profile_yaml = pdto.as_ref().map(|p| p.raw_yaml.clone()).unwrap_or_default();

    let build_tag = state
        .targets
        .read()
        .await
        .iter()
        .find(|t| t.name == build.target_name)
        .map(|t| t.build_tag.clone())
        .unwrap_or_else(|| format!("{}-build", build.distro_profile_id));

    let (base_repo_snapshot_id, repo_snapshot_id, internal_repos) =
        if let Some(pinned) = &leased.pinned_env {
            (
                pinned.base_repo_snapshot_id.clone(),
                pinned.repo_snapshot_id.clone(),
                pinned.internal_repos.clone(),
            )
        } else {
            let snapshot = if let Some(p) = &pdto {
                Some(
                    crate::repo_snapshot::resolve_or_refresh_snapshot(
                        &state,
                        &p.profile,
                        &build_tag,
                        &leased.arch,
                        false,
                        false,
                    )
                    .await,
                )
            } else {
                None
            };
            let base = snapshot
                .as_ref()
                .map(|s| s.base_snapshot_id.clone())
                .unwrap_or_else(|| format!("base-snap-{}-0001", build.distro_profile_id));
            let snap = snapshot
                .as_ref()
                .map(|s| s.id.clone())
                .unwrap_or_else(|| format!("snap-{}-0001", build.distro_profile_id));
            let internal = snapshot
                .as_ref()
                .map(|s| s.internal_repos.clone())
                .unwrap_or_default();
            (base, snap, internal)
        };

    let mut effective_source_prep: Option<SourcePrepOverride> = None;
    if let Some(pkg) = state
        .packages
        .read()
        .await
        .iter()
        .find(|p| p.name == build.package_name)
    {
        let family_key = pdto.as_ref().map(|p| p.family.as_str());
        for key in [Some("default"), family_key, Some(build.distro_profile_id.as_str())]
            .into_iter()
            .flatten()
        {
            if let Some(ov) = pkg.source_prep.get(key) {
                let entry = effective_source_prep.get_or_insert_with(Default::default);
                if ov.prep_cmd.is_some() {
                    entry.prep_cmd = ov.prep_cmd.clone();
                }
                if ov.recipe_subdir.is_some() {
                    entry.recipe_subdir = ov.recipe_subdir.clone();
                }
            }
        }
    }
    if let Some(task_ov) = &leased.source_prep {
        let entry = effective_source_prep.get_or_insert_with(Default::default);
        if task_ov.prep_cmd.is_some() {
            entry.prep_cmd = task_ov.prep_cmd.clone();
        }
        if task_ov.recipe_subdir.is_some() {
            entry.recipe_subdir = task_ov.recipe_subdir.clone();
        }
    }

    let mut workers = state.workers.write().await;
    if let Some(w) = workers.iter_mut().find(|w| w.id == worker_id) {
        w.active_tasks = 1;
    }

    Json(json!({
        "task_id": leased.id,
        "build_id": build.id,
        "package_name": build.package_name,
        "nvr": build.nvr,
        "arch": leased.arch,
        "base_repo_snapshot_id": base_repo_snapshot_id,
        "repo_snapshot_id": repo_snapshot_id,
        "internal_repos": internal_repos,
        "source_uri": build.source_uri,
        "source_ref": build.source_ref,
        "profile_yaml": profile_yaml,
        "extra_deps": leased.extra_deps,
        "compile_cache_mode": build.compile_cache_mode,
        "source_prep": effective_source_prep,
        "skip_prep": leased.skip_prep,
        "source_date_epoch": leased.pinned_env.as_ref().and_then(|p| p.source_date_epoch),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct PushLogReq {
    stage: String,
    stream: String,
    line: String,
}

async fn push_task_log(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
    Json(req): Json<PushLogReq>,
) -> StatusCode {
    let task_meta = state
        .tasks
        .read()
        .await
        .iter()
        .find(|t| t.id == task_id)
        .map(|t| (t.build_id, t.worker_id));
    let Some((bid_opt, wid)) = task_meta else {
        return StatusCode::NOT_FOUND;
    };
    if let Some(worker_id) = wid {
        let mut workers = state.workers.write().await;
        if let Some(w) = workers.iter_mut().find(|w| w.id == worker_id) {
            w.status = "online".into();
            w.last_heartbeat_at = Utc::now();
        }
    }
    let stage_label = match req.stage.as_str() {
        "prep" => Some("preparing"),
        "env" => Some("env_building"),
        "build" => Some("building"),
        "sign" => Some("signing"),
        "repo" => Some("indexing"),
        _ => None,
    };
    if let Some(st) = stage_label {
        state.update_task_stage(task_id, st).await;
    }
    state
        .append_standalone_task_log(task_id, bid_opt, &req.stage, &req.stream, req.line)
        .await;
    let new_state = match req.stage.as_str() {
        "env" => Some(BuildState::EnvBuilding),
        "build" => Some(BuildState::Building),
        _ => None,
    };
    if let (Some(bid), Some(ns)) = (bid_opt, new_state) {
        let mut builds = state.builds.write().await;
        if let Some(b) = builds.iter_mut().find(|b| b.id == bid)
            && !b.state.is_terminal()
        {
            b.state = ns;
        }
    }
    StatusCode::NO_CONTENT
}

async fn download_task_source(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let build_id = state
        .tasks
        .read()
        .await
        .iter()
        .find(|t| t.id == task_id)
        .map(|t| t.build_id)
        .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "task not found" }))))?
        .ok_or((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "task is not linked to a build" })),
        ))?;
    let source_uri = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == build_id)
        .map(|b| b.source_uri.clone())
        .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "build not found" }))))?;
    let Some(key) = source_uri.strip_prefix("store://") else {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "task source_uri is not a store:// artifact" })),
        ));
    };
    if key.is_empty()
        || key.starts_with('/')
        || StdPath::new(key)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid store:// source key" })),
        ));
    }
    let bytes = state.store.get_bytes(key).await.map_err(|e| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("source artifact not found: {e}") })),
        )
    })?;
    let raw_name = StdPath::new(key)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source.bin");
    let safe_name: String = raw_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        .collect();
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/octet-stream")
        .header("x-buildit-source-filename", safe_name)
        .body(axum::body::Body::from(bytes))
        .unwrap())
}

async fn upload_task_artifact(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
    mut multipart: Multipart,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let (build_id_opt, task_arch) = state
        .tasks
        .read()
        .await
        .iter()
        .find(|t| t.id == task_id)
        .map(|t| (t.build_id, t.arch.clone()))
        .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "task not found" }))))?;
    let build_id = build_id_opt.ok_or((
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": "task is not linked to a build" })),
    ))?;

    let mut arch = task_arch;
    let mut filename = String::new();
    let mut kind = String::new();
    let mut claimed_sha = None;
    let mut file_bytes: Option<Vec<u8>> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(multipart_error_response)?
    {
        match field.name().unwrap_or("") {
            "arch" => arch = field.text().await.map_err(multipart_error_response)?,
            "filename" => filename = field.text().await.map_err(multipart_error_response)?,
            "kind" => kind = field.text().await.map_err(multipart_error_response)?,
            "sha256" => {
                claimed_sha = Some(field.text().await.map_err(multipart_error_response)?);
            }
            "file" => {
                if filename.is_empty() {
                    filename = field.file_name().map(ToString::to_string).unwrap_or_default();
                }
                file_bytes = Some(
                    field
                        .bytes()
                        .await
                        .map_err(multipart_error_response)?
                        .to_vec(),
                );
            }
            _ => {}
        }
    }

    let safe_name: String = filename
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        .collect();
    let bytes = file_bytes.ok_or((
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": "missing file bytes" })),
    ))?;
    let actual_sha = hex::encode(Sha256::digest(&bytes));
    if let Some(expected) = claimed_sha
        && expected != actual_sha
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "artifact sha256 mismatch" })),
        ));
    }

    let key = format!("build-artifacts/{build_id}/{safe_name}");
    state.store.put_bytes(&key, &bytes).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
    })?;

    let resolved_kind = if !kind.is_empty() {
        kind
    } else {
        classify_artifact_kind_hub(&safe_name).to_string()
    };

    let unsigned_sha = if safe_name.to_ascii_lowercase().ends_with(".apk") {
        match buildit_signer::split_apk_for_resign(&bytes) {
            Ok(parts) => {
                let mut hasher = Sha256::new();
                hasher.update(&parts.control_tar_gz);
                hasher.update(&parts.data_tar_gz);
                hex::encode(hasher.finalize())
            }
            Err(_) => actual_sha.clone(),
        }
    } else {
        actual_sha.clone()
    };

    let mut builds = state.builds.write().await;
    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
        b.artifacts.retain(|a| a.filename != safe_name);
        b.artifacts.push(BuildArtifactDto {
            filename: safe_name.clone(),
            arch,
            kind: resolved_kind,
            size_bytes: bytes.len() as u64,
            sha256: actual_sha,
            unsigned_sha256: Some(unsigned_sha),
            signed: false,
            download_url: format!("/artifacts/{build_id}/{safe_name}"),
        });
    }
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
struct CompleteTaskReq {
    manifest: BuildManifest,
}

async fn complete_task(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
    Json(req): Json<CompleteTaskReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let (build_id_opt, worker_id, task_snap) = {
        let now = Utc::now();
        let mut tasks = state.tasks.write().await;
        let t = tasks
            .iter_mut()
            .find(|t| t.id == task_id)
            .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "task not found" }))))?;
        t.state = "succeeded".into();
        t.stage = Some("done".into());
        t.finished_at = Some(now);
        t.result_json = json!({
            "env_key": req.manifest.env_key,
            "env_cache_hit": req.manifest.env_cache_hit,
            "base_cache_hit": req.manifest.base_cache_hit,
            "source_commit": req.manifest.source_commit,
        });
        (t.build_id, t.worker_id, t.clone())
    };
    let build_id = build_id_opt.ok_or((
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": "task is not linked to a build" })),
    ))?;
    if let Some(db) = &state.db {
        let _ = db.upsert_task(&task_snap).await;
    }

    if let Some(wid) = worker_id {
        let mut workers = state.workers.write().await;
        if let Some(w) = workers.iter_mut().find(|w| w.id == wid) {
            w.active_tasks = 0;
        }
    }

    let mut manifest = req.manifest;
    let build_snap = {
        let mut builds = state.builds.write().await;
        let b = builds
            .iter_mut()
            .find(|b| b.id == build_id)
            .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "build not found" }))))?;
        b.env_key = Some(manifest.env_key.clone());
        b.env_cache_hit = Some(manifest.env_cache_hit);
        b.base_cache_hit = Some(manifest.base_cache_hit);
        if manifest.source_commit.is_some() {
            b.source_commit = manifest.source_commit.clone();
        }
        b.manifest = Some(manifest.clone());
        if !b.is_scratch {
            b.state = BuildState::Signing;
        }
        b.clone()
    };

    // Update env_images cache table + render Dockerfiles for inspection in UI.
    let profile_dto = state
        .profiles
        .read()
        .await
        .iter()
        .find(|p| p.id == build_snap.distro_profile_id)
        .cloned();
    if let Some(pdto) = &profile_dto {
        let driver = driver_for_family(pdto.profile.family);
        let base_snap_id = if manifest.base_repo_snapshot_id.is_empty() {
            manifest.repo_snapshot_id.clone()
        } else {
            manifest.base_repo_snapshot_id.clone()
        };
        let base_spec = BaseEnvCacheSpec::from_profile(
            &pdto.profile,
            &manifest.arch,
            &base_snap_id,
            driver.driver_version(),
        );
        let env_spec = EnvCacheSpec::from_base_deps_and_repos(
            &base_spec,
            &manifest.repo_snapshot_id,
            &manifest.resolved_build_deps,
            manifest.internal_repos.clone(),
            Default::default(),
        );
        let base_ref = format_oci_ref(
            &state.cfg.registry,
            &pdto.id,
            &manifest.arch,
            &format!("base-{}", &manifest.base_env_key[..16]),
        );
        let base_df = driver.render_base_dockerfile(&base_spec, &pdto.profile).ok();
        let buildroot_df = driver
            .render_buildroot_dockerfile(&base_ref, &env_spec, &pdto.profile)
            .ok();

        let internal_pkg_names = {
            let targets = state.targets.read().await;
            let build_tag = targets
                .iter()
                .find(|t| t.name == build_snap.target_name)
                .map(|t| t.build_tag.clone())
                .unwrap_or_default();
            drop(targets);
            let tags = state.tags.read().await;
            let chain = crate::repo_snapshot::resolve_tag_chain(&tags, &build_tag);
            drop(tags);
            let builds = state.builds.read().await;
            crate::repo_snapshot::tag_internal_package_names(&builds, &chain)
        };
        buildit_core::InstalledPackage::deduplicate(&mut manifest.installed_packages);
        buildit_core::InstalledPackage::deduplicate(&mut manifest.base_installed_packages);
        for pkg in &mut manifest.installed_packages {
            if internal_pkg_names.contains(&pkg.name) {
                pkg.source = buildit_core::InstalledPackageSource::Internal;
            }
        }

        let mut envs = state.env_images.write().await;
        if let Some(base_img) = envs.iter_mut().find(|e| e.env_key == manifest.base_env_key) {
            if manifest.base_cache_hit {
                base_img.hit_count += 1;
            }
            if let Some(sz) = manifest.base_image_size_bytes
                && sz > 0
            {
                base_img.size_bytes = sz;
            }
            if !manifest.base_installed_packages.is_empty() {
                base_img.installed_packages = manifest.base_installed_packages.clone();
            } else if !base_img.installed_packages.is_empty() {
                manifest.base_installed_packages = base_img.installed_packages.clone();
            }
            base_img.repo_snapshot_id = Some(base_snap_id.clone());
            base_img.last_used_at = Utc::now();
        } else {
            envs.push(EnvImageRecord {
                env_key: manifest.base_env_key.clone(),
                layer_kind: EnvLayerKind::Base,
                parent_env_key: None,
                distro_profile_id: pdto.id.clone(),
                arch: manifest.arch.clone(),
                buildroot_mode: manifest.buildroot_mode,
                repo_snapshot_id: Some(base_snap_id.clone()),
                oci_ref: base_ref,
                oci_digest: None,
                deps: pdto.profile.buildroot.base_packages.clone(),
                installed_packages: manifest.base_installed_packages.clone(),
                size_bytes: manifest.base_image_size_bytes.unwrap_or(0),
                hit_count: 1,
                pinned: false,
                last_used_at: Utc::now(),
                created_at: Utc::now(),
            });
        }
        if let Some(buildroot_img) = envs.iter_mut().find(|e| e.env_key == manifest.env_key) {
            if manifest.env_cache_hit {
                buildroot_img.hit_count += 1;
            }
            if let Some(sz) = manifest.env_image_size_bytes
                && sz > 0
            {
                buildroot_img.size_bytes = sz;
            }
            if !manifest.installed_packages.is_empty() {
                buildroot_img.installed_packages = manifest.installed_packages.clone();
            } else if !buildroot_img.installed_packages.is_empty() {
                manifest.installed_packages = buildroot_img.installed_packages.clone();
            }
            buildroot_img.repo_snapshot_id = Some(manifest.repo_snapshot_id.clone());
            buildroot_img.last_used_at = Utc::now();
        } else {
            envs.push(EnvImageRecord {
                env_key: manifest.env_key.clone(),
                layer_kind: EnvLayerKind::Buildroot,
                parent_env_key: Some(manifest.base_env_key.clone()),
                distro_profile_id: pdto.id.clone(),
                arch: manifest.arch.clone(),
                buildroot_mode: manifest.buildroot_mode,
                repo_snapshot_id: Some(manifest.repo_snapshot_id.clone()),
                oci_ref: manifest.env_image_ref.clone(),
                oci_digest: manifest.env_image_digest.clone(),
                deps: manifest.resolved_build_deps.clone(),
                installed_packages: manifest.installed_packages.clone(),
                size_bytes: manifest.env_image_size_bytes.unwrap_or(0),
                hit_count: 1,
                pinned: false,
                last_used_at: Utc::now(),
                created_at: Utc::now(),
            });
        }
        let saved_base = envs.iter().find(|e| e.env_key == manifest.base_env_key).cloned();
        let saved_br = envs.iter().find(|e| e.env_key == manifest.env_key).cloned();
        drop(envs);
        if let Some(db) = &state.db {
            if let Some(bi) = &saved_base
                && let Err(e) = db.upsert_env_image(bi).await
            {
                tracing::warn!(env_key = %bi.env_key, error = %e, "failed to upsert base env_image");
            }
            if let Some(br) = &saved_br
                && let Err(e) = db.upsert_env_image(br).await
            {
                tracing::warn!(env_key = %br.env_key, error = %e, "failed to upsert buildroot env_image");
            }
        }

        let mut builds = state.builds.write().await;
        if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
            b.manifest = Some(manifest.clone());
            b.base_dockerfile = base_df;
            b.buildroot_dockerfile = buildroot_df;
        }
    }

    // Resolve real NVR from built binary artifacts for webhook builds before
    // signing and publishing (respecting formal NVR immutability).
    let mut build_snap = build_snap;
    if build_snap.source_type == SourceType::Webhook && !build_snap.artifacts.is_empty() {
        let filenames: Vec<String> = build_snap
            .artifacts
            .iter()
            .map(|a| a.filename.clone())
            .collect();
        if let Some(resolved_nvr) = resolve_nvr_from_artifacts(
            &build_snap.package_name,
            &build_snap.nvr,
            build_snap.is_scratch,
            build_snap.source_commit.as_deref(),
            &filenames,
        ) {
            let can_rename = if build_snap.is_scratch {
                true
            } else {
                !state.builds.read().await.iter().any(|b| {
                    b.id != build_id
                        && !b.is_scratch
                        && b.distro_profile_id == build_snap.distro_profile_id
                        && b.nvr == resolved_nvr
                        && b.state == BuildState::Succeeded
                })
            };
            if can_rename {
                let old_nvr = build_snap.nvr.clone();
                {
                    let mut builds = state.builds.write().await;
                    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
                        b.nvr = resolved_nvr.clone();
                        build_snap.nvr = resolved_nvr.clone();
                    }
                }
                if let Some(db) = &state.db {
                    let _ = db.upsert_build(&build_snap).await;
                }
                state
                    .append_log(
                        build_id,
                        "build",
                        "system",
                        format!("[hub] resolved webhook NVR: {old_nvr} -> {resolved_nvr}"),
                    )
                    .await;
            } else {
                state
                    .append_log(
                        build_id,
                        "build",
                        "system",
                        format!(
                            "[hub] warning: resolved formal NVR {resolved_nvr} already succeeded for {}; keeping {}",
                            build_snap.distro_profile_id, build_snap.nvr
                        ),
                    )
                    .await;
            }
        }
    }

    // Always sign artifacts in the isolated signer runtime (both formal and
    // scratch builds), persisting signed bytes back to build-artifacts/{id}/.
    // Only formal builds publish to and index the target's destination tag repo.
    if let Some(pdto) = profile_dto {
        let artifact_paths =
            stage_artifacts_for_signing(&state, build_id, &build_snap.artifacts).await;
        let should_mark_signed = pdto.profile.repo.sign_algo != SignAlgo::None;

        if artifact_paths.is_empty() {
            let mut builds = state.builds.write().await;
            if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
                b.state = BuildState::Succeeded;
                b.finished_at = Some(Utc::now());
            }
        } else if build_snap.is_scratch {
            let repo_root = state
                .cfg
                .data_dir
                .join("scratch-sign")
                .join(build_id.to_string());
            state
                .append_log(
                    build_id,
                    "sign",
                    "system",
                    format!(
                        "[signer] running isolated signing for scratch build {} (not published to any tag repo)",
                        build_snap.nvr
                    ),
                )
                .await;

            let sign_task = state
                .start_hub_task(
                    "sign",
                    "signBuild",
                    &build_snap.created_by,
                    format!("{} (scratch)", build_snap.nvr),
                    &manifest.arch,
                    Some(build_id),
                    Some(task_id),
                    json!({
                        "build_id": build_id,
                        "nvr": build_snap.nvr,
                        "is_scratch": true,
                        "artifact_count": artifact_paths.len(),
                    }),
                )
                .await;
            let sign_res = sign_and_index_for_profile(
                &state,
                &pdto,
                &artifact_paths,
                &repo_root,
                &manifest.arch,
            )
            .await;
            match sign_res {
                Ok(signed) => {
                    copy_signed_artifacts_to_store(
                        &state,
                        build_id,
                        &repo_root,
                        &manifest.arch,
                        should_mark_signed,
                    )
                    .await;
                    let _ = tokio::fs::remove_dir_all(&repo_root).await;
                    info!(build_id = %build_id, count = signed.signed_files.len(), "isolated scratch signing complete");
                    state
                        .append_standalone_task_log(
                            sign_task.id,
                            Some(build_id),
                            "sign",
                            "system",
                            format!(
                                "[signer] signed {} scratch artifact(s) (not published to any tag repo)",
                                signed.signed_files.len()
                            ),
                        )
                        .await;
                    state
                        .finish_hub_task(
                            sign_task.id,
                            json!({ "signed_count": signed.signed_files.len() }),
                        )
                        .await;
                    let mut builds = state.builds.write().await;
                    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
                        b.state = BuildState::Succeeded;
                        b.finished_at = Some(Utc::now());
                    }
                }
                Err(e) => {
                    let _ = tokio::fs::remove_dir_all(&repo_root).await;
                    error!(build_id = %build_id, error = %e, "isolated scratch signing failed");
                    state
                        .append_standalone_task_log(
                            sign_task.id,
                            Some(build_id),
                            "sign",
                            "stderr",
                            format!("[signer] ERROR: {e}"),
                        )
                        .await;
                    state
                        .fail_hub_task(sign_task.id, e.to_string(), json!({}))
                        .await;
                    let mut builds = state.builds.write().await;
                    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
                        b.state = BuildState::Failed;
                        b.error_summary = Some(e.to_string());
                        b.finished_at = Some(Utc::now());
                    }
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": e.to_string() })),
                    ));
                }
            }
        } else {
            let dest_tag = state
                .targets
                .read()
                .await
                .iter()
                .find(|t| t.name == build_snap.target_name)
                .map(|t| t.dest_tag.clone())
                .unwrap_or_else(|| "candidate".into());

            let repo_root = state
                .cfg
                .data_dir
                .join("repo")
                .join(&build_snap.distro_profile_id)
                .join(&dest_tag);

            state
                .append_log(
                    build_id,
                    "sign",
                    "system",
                    format!(
                        "[signer] running isolated signing & repo indexing for {} -> {dest_tag}",
                        build_snap.nvr
                    ),
                )
                .await;

            let repo_task = state
                .start_hub_task(
                    "repo",
                    "newRepo",
                    &build_snap.created_by,
                    format!("{} → {dest_tag}", build_snap.nvr),
                    &manifest.arch,
                    Some(build_id),
                    Some(task_id),
                    json!({
                        "build_id": build_id,
                        "distro_profile_id": build_snap.distro_profile_id,
                        "dest_tag": dest_tag,
                        "artifact_count": artifact_paths.len(),
                    }),
                )
                .await;
            let prefix = format!("repo/{}/{dest_tag}", build_snap.distro_profile_id);
            match publish_tag_repo_with_store(
                &state,
                &pdto,
                &artifact_paths,
                &repo_root,
                &prefix,
                &manifest.arch,
                Some((build_id, should_mark_signed)),
            )
            .await
            {
                Ok(signed) => {
                    info!(build_id = %build_id, index_sha = %signed.index_sha256, "isolated sign & repo index complete");
                    state
                        .append_standalone_task_log(
                            repo_task.id,
                            Some(build_id),
                            "repo",
                            "system",
                            format!(
                                "[repo] signed {} artifacts & indexed (sha256={})",
                                signed.signed_files.len(),
                                &signed.index_sha256[..signed.index_sha256.len().min(16)]
                            ),
                        )
                        .await;
                    let dest_tag_for_snap = dest_tag.clone();
                    let index_sha_for_task = signed.index_sha256.clone();
                    let signed_count = signed.signed_files.len();
                    let mut builds = state.builds.write().await;
                    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
                        b.state = BuildState::Succeeded;
                        b.repo_index_sha256 = Some(signed.index_sha256);
                        b.tags = vec![dest_tag];
                        b.finished_at = Some(Utc::now());
                    }
                    drop(builds);
                    // Refresh internal repo snapshot for the destination tag so downstream
                    // builds (including Chain Build nodes) immediately observe the new index.
                    let snap = crate::repo_snapshot::resolve_or_refresh_snapshot(
                        &state,
                        &pdto.profile,
                        &dest_tag_for_snap,
                        &manifest.arch,
                        false,
                        false,
                    )
                    .await;
                    state
                        .finish_hub_task(
                            repo_task.id,
                            json!({
                                "dest_tag": dest_tag_for_snap,
                                "signed_count": signed_count,
                                "index_sha256": index_sha_for_task,
                                "snapshot_id": snap.id,
                            }),
                        )
                        .await;
                }
                Err(e) => {
                    error!(build_id = %build_id, error = %e, "isolated sign/index failed");
                    state
                        .append_standalone_task_log(
                            repo_task.id,
                            Some(build_id),
                            "sign",
                            "stderr",
                            format!("[signer] ERROR: {e}"),
                        )
                        .await;
                    state
                        .fail_hub_task(repo_task.id, e.to_string(), json!({}))
                        .await;
                    let mut builds = state.builds.write().await;
                    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
                        b.state = BuildState::Failed;
                        b.error_summary = Some(e.to_string());
                        b.finished_at = Some(Utc::now());
                    }
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": e.to_string() })),
                    ));
                }
            }
        }
    } else {
        let mut builds = state.builds.write().await;
        if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
            b.state = BuildState::Succeeded;
            b.finished_at = Some(Utc::now());
        }
    }

    let final_build = state
        .builds
        .read()
        .await
        .iter()
        .find(|b| b.id == build_id)
        .cloned();
    if let Some(fb) = &final_build {
        if let Some(db) = &state.db
            && let Err(e) = db.upsert_build(fb).await
        {
            tracing::warn!(build_id = %fb.id, error = %e, "failed to upsert completed build");
        }
        // Persist SPDX SBOM, CycloneDX SBOM, and SLSA v1.0 Provenance attestations.
        let family = state
            .profiles
            .read()
            .await
            .iter()
            .find(|p| p.id == fb.distro_profile_id)
            .map(|p| p.family);
        let public_base = state.cfg.public_base_url.as_deref();
        if let Ok(bytes) = serde_json::to_vec_pretty(&generate_spdx_sbom(fb, family, public_base)) {
            let _ = state
                .store
                .put_bytes(&format!("build-artifacts/{build_id}/sbom.spdx.json"), &bytes)
                .await;
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&generate_cyclonedx_sbom(fb, family)) {
            let _ = state
                .store
                .put_bytes(&format!("build-artifacts/{build_id}/sbom.cdx.json"), &bytes)
                .await;
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&generate_slsa_provenance(fb, public_base)) {
            let _ = state
                .store
                .put_bytes(
                    &format!("build-artifacts/{build_id}/provenance.slsa.json"),
                    &bytes,
                )
                .await;
        }
        // If this build is a verification rebuild, compute & persist ReproReport.
        let orig_id = state.pending_repro_checks.write().await.remove(&build_id);
        if let Some(orig_build_id) = orig_id
            && let Some(orig_build) = state
                .builds
                .read()
                .await
                .iter()
                .find(|b| b.id == orig_build_id)
                .cloned()
        {
            let report = compare_builds(&orig_build, fb, state.store.as_ref()).await;
            state.repro_reports.write().await.push(report.clone());
            if let Some(db) = &state.db {
                let _ = db.upsert_repro_report(&report).await;
            }
        }
    }
    state
        .append_log(build_id, "done", "system", "[done] build succeeded".into())
        .await;
    on_build_terminal(state.clone(), build_id, true).await;
    Ok(Json(json!({ "status": "ok", "build_id": build_id })))
}

#[derive(Deserialize)]
struct FailTaskReq {
    error: String,
}

async fn fail_task(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
    Json(req): Json<FailTaskReq>,
) -> StatusCode {
    let (build_id_opt, worker_id, task_snap) = {
        let now = Utc::now();
        let mut tasks = state.tasks.write().await;
        let Some(t) = tasks.iter_mut().find(|t| t.id == task_id) else {
            return StatusCode::NOT_FOUND;
        };
        t.state = "failed".into();
        t.stage = Some("error".into());
        t.finished_at = Some(now);
        t.error_message = Some(req.error.clone());
        (t.build_id, t.worker_id, t.clone())
    };
    if let Some(wid) = worker_id {
        let mut workers = state.workers.write().await;
        if let Some(w) = workers.iter_mut().find(|w| w.id == wid) {
            w.active_tasks = 0;
        }
    }
    state
        .append_standalone_task_log(
            task_id,
            build_id_opt,
            "error",
            "stderr",
            format!("[error] {}", req.error),
        )
        .await;
    let failed_build = if let Some(build_id) = build_id_opt {
        let mut builds = state.builds.write().await;
        if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
            b.state = BuildState::Failed;
            b.error_summary = Some(req.error);
            b.finished_at = Some(Utc::now());
            Some(b.clone())
        } else {
            None
        }
    } else {
        None
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_task(&task_snap).await;
        if let Some(fb) = &failed_build {
            let _ = db.upsert_build(fb).await;
        }
    }
    if let Some(build_id) = build_id_opt {
        on_build_terminal(state.clone(), build_id, false).await;
    }
    StatusCode::NO_CONTENT
}

fn trim_opt_str(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

async fn list_webhooks(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<WebhookDto>>, (StatusCode, Json<serde_json::Value>)> {
    let _p = require_principal(&state, &headers).await?;
    let hooks = state.webhooks.read().await;
    Ok(Json(hooks.iter().map(WebhookDto::from).collect()))
}

#[derive(Deserialize)]
struct CreateWebhookReq {
    name: String,
    provider: String,
    repo_url: String,
    #[serde(default)]
    package_name: Option<String>,
    branch_pattern: String,
    target_name: String,
    secret: String,
    #[serde(default)]
    status_token: Option<String>,
    #[serde(default)]
    api_base_url: Option<String>,
    #[serde(default = "default_true_bool")]
    scratch_on_pr: bool,
    #[serde(default = "default_true_bool")]
    scratch_on_push: bool,
    #[serde(default = "default_true_bool")]
    enabled: bool,
}
fn default_true_bool() -> bool {
    true
}

async fn require_webhook_writer(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Principal, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(state, headers).await?;
    if (state.cfg.auth_required || p.provider != "anonymous")
        && !p.has_role(Role::Maintainer)
        && !p.has_role(Role::Admin)
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "maintainer or admin role required" })),
        ));
    }
    Ok(p)
}

async fn create_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<WebhookDto>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_webhook_writer(&state, &headers).await?;
    let req: CreateWebhookReq = serde_json::from_slice(&body).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("invalid webhook payload: {e}") })),
        )
    })?;
    let name = req.name.trim().to_string();
    let provider = req.provider.trim().to_ascii_lowercase();
    let repo_url = req.repo_url.trim().to_string();
    let target_name = req.target_name.trim().to_string();
    let secret = req.secret.trim().to_string();
    if name.is_empty() || repo_url.is_empty() || target_name.is_empty() || secret.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "name, repo_url, target_name, and secret are required" })),
        ));
    }
    if !is_supported_provider(&provider) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unsupported provider '{provider}'; expected github, gitlab, or gitea") })),
        ));
    }
    let target_exists = state
        .targets
        .read()
        .await
        .iter()
        .any(|t| t.name == target_name);
    if !target_exists {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("target '{target_name}' not found") })),
        ));
    }
    let branch_pattern = {
        let bp = req.branch_pattern.trim();
        if bp.is_empty() {
            "*".to_string()
        } else {
            bp.to_string()
        }
    };
    let rec = WebhookRecord {
        id: Uuid::new_v4(),
        name,
        provider,
        repo_url,
        package_name: trim_opt_str(req.package_name),
        api_base_url: trim_opt_str(req.api_base_url),
        branch_pattern,
        target_name,
        secret,
        status_token: trim_opt_str(req.status_token),
        scratch_on_pr: req.scratch_on_pr,
        scratch_on_push: req.scratch_on_push,
        enabled: req.enabled,
        created_at: Utc::now(),
    };
    let dto = WebhookDto::from(&rec);
    state.webhooks.write().await.push(rec.clone());
    if let Some(db) = &state.db
        && let Err(e) = db.upsert_webhook(&rec).await
    {
        tracing::warn!(webhook_id = %rec.id, error = %e, "failed to persist webhook");
    }
    state
        .record_audit(&p.subject, "create_webhook", "webhook", &rec.id.to_string())
        .await;
    Ok((StatusCode::CREATED, Json(dto)))
}

#[derive(Deserialize)]
struct UpdateWebhookReq {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    repo_url: Option<String>,
    #[serde(default)]
    package_name: Option<String>,
    #[serde(default)]
    branch_pattern: Option<String>,
    #[serde(default)]
    target_name: Option<String>,
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    status_token: Option<String>,
    #[serde(default)]
    clear_status_token: bool,
    #[serde(default)]
    api_base_url: Option<String>,
    #[serde(default)]
    scratch_on_pr: Option<bool>,
    #[serde(default)]
    scratch_on_push: Option<bool>,
    #[serde(default)]
    enabled: Option<bool>,
}

async fn update_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: axum::body::Bytes,
) -> Result<Json<WebhookDto>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_webhook_writer(&state, &headers).await?;
    let req: UpdateWebhookReq = serde_json::from_slice(&body).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("invalid webhook update payload: {e}") })),
        )
    })?;
    if let Some(ref prov) = req.provider {
        let p_lc = prov.trim().to_ascii_lowercase();
        if !is_supported_provider(&p_lc) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("unsupported provider '{p_lc}'") })),
            ));
        }
    }
    if let Some(ref tg) = req.target_name {
        let tg_trim = tg.trim();
        let exists = state.targets.read().await.iter().any(|t| t.name == tg_trim);
        if !exists {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("target '{tg_trim}' not found") })),
            ));
        }
    }
    let updated = {
        let mut hooks = state.webhooks.write().await;
        let Some(hook) = hooks.iter_mut().find(|w| w.id == id) else {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "webhook not found" })),
            ));
        };
        if let Some(v) = req.name {
            let t = v.trim();
            if !t.is_empty() {
                hook.name = t.to_string();
            }
        }
        if let Some(v) = req.provider {
            hook.provider = v.trim().to_ascii_lowercase();
        }
        if let Some(v) = req.repo_url {
            let t = v.trim();
            if !t.is_empty() {
                hook.repo_url = t.to_string();
            }
        }
        if let Some(v) = req.package_name {
            hook.package_name = trim_opt_str(Some(v));
        }
        if let Some(v) = req.api_base_url {
            hook.api_base_url = trim_opt_str(Some(v));
        }
        if let Some(v) = req.branch_pattern {
            let t = v.trim();
            hook.branch_pattern = if t.is_empty() {
                "*".to_string()
            } else {
                t.to_string()
            };
        }
        if let Some(v) = req.target_name {
            hook.target_name = v.trim().to_string();
        }
        if let Some(v) = req.secret {
            let t = v.trim();
            if !t.is_empty() {
                hook.secret = t.to_string();
            }
        }
        if req.clear_status_token {
            hook.status_token = None;
        } else if let Some(v) = req.status_token {
            let t = v.trim();
            if !t.is_empty() {
                hook.status_token = Some(t.to_string());
            }
        }
        if let Some(v) = req.scratch_on_pr {
            hook.scratch_on_pr = v;
        }
        if let Some(v) = req.scratch_on_push {
            hook.scratch_on_push = v;
        }
        if let Some(v) = req.enabled {
            hook.enabled = v;
        }
        hook.clone()
    };
    if let Some(db) = &state.db
        && let Err(e) = db.upsert_webhook(&updated).await
    {
        tracing::warn!(webhook_id = %updated.id, error = %e, "failed to update webhook");
    }
    state
        .record_audit(
            &p.subject,
            "update_webhook",
            "webhook",
            &updated.id.to_string(),
        )
        .await;
    Ok(Json(WebhookDto::from(&updated)))
}

async fn delete_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let p = require_webhook_writer(&state, &headers).await?;
    let removed = {
        let mut hooks = state.webhooks.write().await;
        let before = hooks.len();
        hooks.retain(|w| w.id != id);
        hooks.len() < before
    };
    if !removed {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "webhook not found" })),
        ));
    }
    if let Some(db) = &state.db
        && let Err(e) = db.delete_webhook(id).await
    {
        tracing::warn!(webhook_id = %id, error = %e, "failed to delete webhook from db");
    }
    state
        .record_audit(&p.subject, "delete_webhook", "webhook", &id.to_string())
        .await;
    Ok(StatusCode::NO_CONTENT)
}

async fn receive_webhook(
    State(state): State<AppState>,
    Path((provider, id)): Path<(String, Uuid)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let provider = provider.trim().to_ascii_lowercase();
    let hook = state
        .webhooks
        .read()
        .await
        .iter()
        .find(|w| w.id == id && w.provider == provider && w.enabled)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({ "error": "webhook not found" }))))?;

    let valid = match provider.as_str() {
        "github" => headers
            .get("x-hub-signature-256")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|sig| verify_hmac_sha256(&hook.secret, &body, sig)),
        "gitea" => headers
            .get("x-gitea-signature")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|sig| verify_hmac_sha256(&hook.secret, &body, sig)),
        "gitlab" => headers
            .get("x-gitlab-token")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|tok| verify_shared_token(&hook.secret, tok)),
        _ => false,
    };
    if !valid {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "webhook signature verification failed" })),
        ));
    }

    let payload: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let event = match parse_webhook_event(&provider, &headers, &payload) {
        WebhookEvent::Ignored { reason } => {
            return Ok(Json(json!({
                "ignored": true,
                "reason": reason,
            })));
        }
        WebhookEvent::Build(ev) => ev,
    };

    if !branch_matches_pattern(&hook.branch_pattern, &event.git_ref) {
        return Ok(Json(json!({
            "ignored": true,
            "reason": format!(
                "ref '{}' does not match branch_pattern '{}'",
                event.git_ref, hook.branch_pattern
            ),
            "event": event.event_kind,
            "git_ref": event.git_ref,
        })));
    }

    let pkg_name = derive_package_name(&hook.repo_url, hook.package_name.as_deref());
    let is_scratch = if event.is_pr {
        hook.scratch_on_pr
    } else {
        hook.scratch_on_push
    };
    let nvr = format_webhook_nvr(&pkg_name, &event, is_scratch);

    let rec = enqueue_build(
        state.clone(),
        EnqueueBuildParams {
            target_name: hook.target_name,
            package_name: pkg_name,
            nvr,
            source_type: SourceType::Webhook,
            source_uri: hook.repo_url,
            source_ref: event.git_ref.clone(),
            source_commit: event.commit_sha.clone(),
            arches: vec![],
            build_deps: vec![],
            is_scratch,
            compile_cache_mode: CompileCacheMode::Strict,
            source_prep: None,
            pinned_env: None,
            skip_prep: false,
            actor: format!("webhook:{provider}"),
        },
    )
    .await?;

    emit_webhook_commit_status(
        state,
        &rec,
        CommitStatusState::Pending,
        format!("Build {} queued", rec.nvr),
    )
    .await;

    Ok(Json(json!({
        "triggered_build_id": rec.id,
        "nvr": rec.nvr,
        "state": rec.state,
        "is_scratch": rec.is_scratch,
        "event": event.event_kind,
        "git_ref": event.git_ref,
        "source_commit": rec.source_commit,
    })))
}

async fn download_artifact(
    State(state): State<AppState>,
    Path((build_id, filename)): Path<(Uuid, String)>,
) -> Result<Response, StatusCode> {
    let key = format!("build-artifacts/{build_id}/{filename}");
    let bytes = state.store.get_bytes(&key).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let etag = format!("\"{}\"", hex::encode(Sha256::digest(&bytes)));
    Ok((
        StatusCode::OK,
        [
            (http::header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (
                http::header::CACHE_CONTROL,
                "public, max-age=31536000, immutable".to_string(),
            ),
            (http::header::ETAG, etag),
        ],
        bytes,
    )
        .into_response())
}

struct RepoDirEntry {
    name: String,
    is_dir: bool,
    size_bytes: Option<u64>,
    modified_utc: Option<String>,
}

fn is_valid_repo_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains('\0')
}

fn normalize_repo_subpath(raw: &str) -> Option<(Vec<String>, bool)> {
    let is_dir = raw.ends_with('/');
    let trimmed = if is_dir { &raw[..raw.len() - 1] } else { raw };
    if trimmed.is_empty() {
        return Some((Vec::new(), true));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if !is_valid_repo_segment(seg) {
            return None;
        }
        parts.push(seg.to_string());
    }
    Some((parts, is_dir))
}

fn wants_html(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(http::header::ACCEPT).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    for part in raw.split(',') {
        let mut iter = part.split(';').map(str::trim);
        let media = iter.next().unwrap_or("").to_ascii_lowercase();
        if media == "text/html" || media == "application/xhtml+xml" {
            let mut rejected = false;
            for param in iter {
                let kv = param.to_ascii_lowercase();
                if let Some(q) = kv.strip_prefix("q=") {
                    if q.trim().parse::<f32>().ok() == Some(0.0) {
                        rejected = true;
                    }
                }
            }
            if !rejected {
                return true;
            }
        }
    }
    false
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn encode_url_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KiB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MiB", b / MIB)
    } else {
        format!("{:.2} GiB", b / GIB)
    }
}

fn format_repo_display_path(segments: &[String]) -> String {
    if segments.is_empty() {
        "/repo/".to_string()
    } else {
        format!("/repo/{}/", segments.join("/"))
    }
}

fn format_repo_href(segments: &[String], is_dir: bool) -> String {
    if segments.is_empty() {
        return "/repo/".to_string();
    }
    let joined = segments
        .iter()
        .map(|s| encode_url_segment(s))
        .collect::<Vec<_>>()
        .join("/");
    if is_dir {
        format!("/repo/{joined}/")
    } else {
        format!("/repo/{joined}")
    }
}

fn render_repo_not_found(headers: &HeaderMap, request_path: &str) -> Response {
    if wants_html(headers) {
        let safe_path = escape_html(request_path);
        let body = format!(
            r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>404 Not Found — buildit</title>
  <style>
    * {{ box-sizing: border-box; }}
    body {{
      margin: 0; padding: 48px 20px; background: #FFFFFF; color: #111827;
      font-family: Inter, system-ui, -apple-system, sans-serif;
    }}
    main {{ max-width: 720px; margin: 0 auto; }}
    .card {{
      border: 1px solid #E5E7EB; border-radius: 8px; padding: 24px;
      background: #F9FAFB;
    }}
    h1 {{ margin: 0 0 8px; font-size: 18px; font-weight: 600; }}
    p {{ margin: 0 0 16px; font-size: 14px; color: #4B5563; }}
    code {{
      font-family: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 13px; color: #111827;
    }}
    a {{ color: #2563EB; text-decoration: none; font-size: 14px; font-weight: 500; }}
    a:hover {{ text-decoration: underline; }}
  </style>
</head>
<body>
  <main>
    <div class="card">
      <h1>404 Not Found</h1>
      <p>No repository directory or file exists at <code>{safe_path}</code>.</p>
      <a href="/repo/">Browse /repo/</a>
    </div>
  </main>
</body>
</html>
"#
        );
        return (
            StatusCode::NOT_FOUND,
            [
                (http::header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (http::header::VARY, "Accept"),
            ],
            body,
        )
            .into_response();
    }

    (
        StatusCode::NOT_FOUND,
        [
            (http::header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (http::header::VARY, "Accept"),
        ],
        "404 Not Found\n".to_string(),
    )
        .into_response()
}

fn collect_dir_entries(state: &AppState, prefix: &str, keys: &[String]) -> Vec<RepoDirEntry> {
    let mut map: BTreeMap<(bool, String), RepoDirEntry> = BTreeMap::new();
    for key in keys {
        let Some(rel) = key.strip_prefix(prefix) else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        if let Some((dir_name, _)) = rel.split_once('/') {
            if dir_name.is_empty() {
                continue;
            }
            // false sorts directories before true (files).
            map.entry((false, dir_name.to_string())).or_insert(RepoDirEntry {
                name: dir_name.to_string(),
                is_dir: true,
                size_bytes: None,
                modified_utc: None,
            });
        } else {
            let (size_bytes, modified_utc) = state
                .store
                .resolve_local_path(key)
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| {
                    let size = Some(m.len());
                    let mtime = m.modified().ok().map(|t| {
                        chrono::DateTime::<Utc>::from(t)
                            .format("%Y-%m-%d %H:%M:%S UTC")
                            .to_string()
                    });
                    (size, mtime)
                })
                .unwrap_or((None, None));
            map.entry((true, rel.to_string())).or_insert(RepoDirEntry {
                name: rel.to_string(),
                is_dir: false,
                size_bytes,
                modified_utc,
            });
        }
    }
    map.into_values().collect()
}

fn render_repo_listing(
    headers: &HeaderMap,
    segments: &[String],
    entries: &[RepoDirEntry],
) -> Response {
    let display_path = format_repo_display_path(segments);

    if wants_html(headers) {
        let title = format!("Index of {display_path}");
        let mut breadcrumbs = String::from(r#"<a href="/repo/">repo</a>"#);
        let mut crumb_segs = Vec::new();
        for seg in segments {
            crumb_segs.push(seg.clone());
            let href = format_repo_href(&crumb_segs, true);
            breadcrumbs.push_str(r#"<span class="sep">/</span>"#);
            breadcrumbs.push_str(&format!(
                r#"<a href="{href}">{}</a>"#,
                escape_html(seg)
            ));
        }

        let folder_icon = r#"<svg class="icon dir" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><path d="M1.5 3.5a1 1 0 0 1 1-1h3.3l1.4 1.6h6.3a1 1 0 0 1 1 1v7.4a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1V3.5Z"/></svg>"#;
        let file_icon = r#"<svg class="icon file" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><path d="M3.5 2h6l3 3v9a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1Z"/><path d="M9.5 2v3h3"/></svg>"#;

        let mut rows = String::new();
        if !segments.is_empty() {
            let parent_href = format_repo_href(&segments[..segments.len() - 1], true);
            rows.push_str(&format!(
                r#"<tr><td class="name"><a href="{parent_href}">{folder_icon}<span>../</span></a></td><td class="size">—</td><td class="mtime">—</td></tr>"#
            ));
        }

        if entries.is_empty() {
            rows.push_str(
                r#"<tr><td class="empty" colspan="3">Empty directory.</td></tr>"#,
            );
        } else {
            for entry in entries {
                let mut child_segs = segments.to_vec();
                child_segs.push(entry.name.clone());
                let href = format_repo_href(&child_segs, entry.is_dir);
                let label = if entry.is_dir {
                    format!("{}/", entry.name)
                } else {
                    entry.name.clone()
                };
                let icon = if entry.is_dir { folder_icon } else { file_icon };
                let size = if entry.is_dir {
                    "—".to_string()
                } else {
                    entry.size_bytes.map(format_bytes).unwrap_or_else(|| "—".into())
                };
                let mtime = entry.modified_utc.as_deref().unwrap_or("—");
                rows.push_str(&format!(
                    r#"<tr><td class="name"><a href="{href}">{icon}<span>{}</span></a></td><td class="size">{}</td><td class="mtime">{}</td></tr>"#,
                    escape_html(&label),
                    escape_html(&size),
                    escape_html(mtime),
                ));
            }
        }

        let body = format!(
            r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{} — buildit</title>
  <style>
    * {{ box-sizing: border-box; }}
    body {{
      margin: 0; padding: 32px 20px 48px; background: #FFFFFF; color: #111827;
      font-family: Inter, system-ui, -apple-system, sans-serif;
    }}
    main {{ max-width: 960px; margin: 0 auto; }}
    header {{ margin-bottom: 20px; }}
    .eyebrow {{
      font-size: 12px; font-weight: 500; color: #6B7280; margin-bottom: 6px;
      letter-spacing: 0.02em;
    }}
    .crumbs {{
      font-family: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 16px; font-weight: 600; color: #111827; word-break: break-all;
    }}
    .crumbs a {{ color: #2563EB; text-decoration: none; }}
    .crumbs a:hover {{ text-decoration: underline; }}
    .crumbs .sep {{ color: #9CA3AF; margin: 0 4px; font-weight: 400; }}
    .table-wrap {{
      border: 1px solid #E5E7EB; border-radius: 8px; overflow: hidden;
      background: #FFFFFF;
    }}
    table {{ width: 100%; border-collapse: collapse; font-size: 13px; }}
    thead {{ background: #F9FAFB; border-bottom: 1px solid #E5E7EB; }}
    th {{
      text-align: left; padding: 10px 14px; font-size: 12px; font-weight: 600;
      color: #4B5563;
    }}
    th.size, td.size, th.mtime, td.mtime {{ white-space: nowrap; text-align: right; }}
    td {{
      padding: 9px 14px; border-top: 1px solid #E5E7EB;
      font-family: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    }}
    tbody tr:hover {{ background: #F9FAFB; }}
    tbody tr:first-child td {{ border-top: none; }}
    td.name a {{
      display: inline-flex; align-items: center; gap: 8px;
      color: #2563EB; text-decoration: none; word-break: break-all;
    }}
    td.name a:hover {{ text-decoration: underline; }}
    td.size, td.mtime {{ color: #6B7280; font-size: 12px; }}
    td.empty {{ color: #6B7280; font-family: Inter, system-ui, -apple-system, sans-serif; padding: 20px 14px; }}
    .icon {{ width: 15px; height: 15px; flex: 0 0 auto; }}
    .icon.dir {{ color: #2563EB; }}
    .icon.file {{ color: #6B7280; }}
    footer {{ margin-top: 14px; font-size: 12px; color: #6B7280; }}
  </style>
</head>
<body>
  <main>
    <header>
      <div class="eyebrow">buildit repository index</div>
      <div class="crumbs">/{breadcrumbs}/</div>
    </header>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Name</th>
            <th class="size">Size</th>
            <th class="mtime">Modified</th>
          </tr>
        </thead>
        <tbody>
          {rows}
        </tbody>
      </table>
    </div>
    <footer>{} {}</footer>
  </main>
</body>
</html>
"#,
            escape_html(&title),
            entries.len(),
            if entries.len() == 1 { "item" } else { "items" }
        );

        return (
            StatusCode::OK,
            [
                (http::header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (http::header::CACHE_CONTROL, "public, max-age=60"),
                (http::header::VARY, "Accept"),
            ],
            body,
        )
            .into_response();
    }

    let mut lines = vec![format!("Index of {display_path}"), String::new()];
    if entries.is_empty() {
        lines.push("(empty)".to_string());
    } else {
        let name_width = entries
            .iter()
            .map(|e| e.name.len() + usize::from(e.is_dir))
            .max()
            .unwrap_or(0)
            .min(64);
        for entry in entries {
            let label = if entry.is_dir {
                format!("{}/", entry.name)
            } else {
                entry.name.clone()
            };
            if entry.is_dir {
                lines.push(label);
            } else if entry.size_bytes.is_some() || entry.modified_utc.is_some() {
                let size = entry
                    .size_bytes
                    .map(format_bytes)
                    .unwrap_or_else(|| "-".into());
                let mtime = entry.modified_utc.as_deref().unwrap_or("-");
                lines.push(format!("{label:<name_width$}  {size:>10}  {mtime}"));
            } else {
                lines.push(label);
            }
        }
    }
    let body = format!("{}\n", lines.join("\n"));

    (
        StatusCode::OK,
        [
            (http::header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (http::header::CACHE_CONTROL, "public, max-age=60"),
            (http::header::VARY, "Accept"),
        ],
        body,
    )
        .into_response()
}

async fn list_repo_prefix_checked(state: &AppState, prefix: &str) -> Result<Vec<String>, ()> {
    if let Some(local) = state.store.resolve_local_path(prefix) {
        if local.exists() && !local.is_dir() {
            return Err(());
        }
    }
    state.store.list_prefix(prefix).await.map_err(|_| ())
}

async fn serve_repo_root(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let prefix = "repo/";
    let keys = list_repo_prefix_checked(&state, prefix)
        .await
        .unwrap_or_default();
    let entries = collect_dir_entries(&state, prefix, &keys);
    render_repo_listing(&headers, &[], &entries)
}

async fn serve_repo_distro(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(distro): Path<String>,
) -> Response {
    if !is_valid_repo_segment(&distro) {
        return render_repo_not_found(&headers, &format!("/repo/{distro}/"));
    }
    let prefix = format!("repo/{distro}/");
    let keys = match list_repo_prefix_checked(&state, &prefix).await {
        Ok(k) => k,
        Err(()) => return render_repo_not_found(&headers, &format!("/repo/{distro}/")),
    };
    let entries = collect_dir_entries(&state, &prefix, &keys);
    if entries.is_empty() {
        let known_profile = state.profiles.read().await.iter().any(|p| p.id == distro);
        if !known_profile {
            return render_repo_not_found(&headers, &format!("/repo/{distro}/"));
        }
    }
    render_repo_listing(&headers, &[distro], &entries)
}

async fn serve_repo_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((distro, tag)): Path<(String, String)>,
) -> Response {
    if !is_valid_repo_segment(&distro) || !is_valid_repo_segment(&tag) {
        return render_repo_not_found(&headers, &format!("/repo/{distro}/{tag}/"));
    }
    let prefix = format!("repo/{distro}/{tag}/");
    let keys = match list_repo_prefix_checked(&state, &prefix).await {
        Ok(k) => k,
        Err(()) => return render_repo_not_found(&headers, &format!("/repo/{distro}/{tag}/")),
    };
    let entries = collect_dir_entries(&state, &prefix, &keys);
    if entries.is_empty() {
        let known_tag = state
            .tags
            .read()
            .await
            .iter()
            .any(|t| t.distro_profile_id == distro && t.name == tag);
        if !known_tag {
            return render_repo_not_found(&headers, &format!("/repo/{distro}/{tag}/"));
        }
    }
    render_repo_listing(&headers, &[distro, tag], &entries)
}

async fn serve_repo_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((distro, tag, path)): Path<(String, String, String)>,
) -> Response {
    let request_path = format!("/repo/{distro}/{tag}/{path}");
    if !is_valid_repo_segment(&distro) || !is_valid_repo_segment(&tag) {
        return render_repo_not_found(&headers, &request_path);
    }
    let Some((sub_segments, explicit_dir)) = normalize_repo_subpath(&path) else {
        return render_repo_not_found(&headers, &request_path);
    };
    if sub_segments.is_empty() {
        return serve_repo_tag(State(state), headers, Path((distro, tag))).await;
    }

    let rel_path = sub_segments.join("/");
    let key = format!("repo/{distro}/{tag}/{rel_path}");

    if !explicit_dir {
        if let Ok(bytes) = state.store.get_bytes(&key).await {
            let content_type = if rel_path.ends_with(".xml") {
                "application/xml"
            } else if rel_path.ends_with(".gz") {
                "application/gzip"
            } else if rel_path.ends_with(".zst") {
                "application/zstd"
            } else {
                "application/octet-stream"
            };
            let cache_control =
                if rel_path.contains("repodata") || rel_path.ends_with("APKINDEX.tar.gz") {
                    "public, max-age=60"
                } else {
                    "public, max-age=86400"
                };
            let etag = format!("\"{}\"", hex::encode(Sha256::digest(&bytes)));
            return (
                StatusCode::OK,
                [
                    (http::header::CONTENT_TYPE, content_type.to_string()),
                    (http::header::CACHE_CONTROL, cache_control.to_string()),
                    (http::header::ETAG, etag),
                ],
                bytes,
            )
                .into_response();
        }
    }

    let prefix = format!("{key}/");
    let keys = match list_repo_prefix_checked(&state, &prefix).await {
        Ok(k) => k,
        Err(()) => return render_repo_not_found(&headers, &request_path),
    };
    let entries = collect_dir_entries(&state, &prefix, &keys);
    if entries.is_empty() {
        return render_repo_not_found(&headers, &request_path);
    }
    let mut all_segments = Vec::with_capacity(2 + sub_segments.len());
    all_segments.push(distro);
    all_segments.push(tag);
    all_segments.extend(sub_segments);
    render_repo_listing(&headers, &all_segments, &entries)
}

#[derive(Deserialize, Default)]
struct TagRepoQuery {
    arch: Option<String>,
    kind: Option<String>,
    package: Option<String>,
    #[serde(alias = "q")]
    search: Option<String>,
}

#[derive(Deserialize, Default)]
struct ListTagReposQuery {
    distro: Option<String>,
    tag: Option<String>,
    arch: Option<String>,
    kind: Option<String>,
    package: Option<String>,
    #[serde(alias = "q")]
    search: Option<String>,
    #[serde(default)]
    include_archived: bool,
}

#[derive(Debug, Clone, Serialize)]
struct RepoPackageEntry {
    filename: String,
    path: String,
    download_url: String,
    arch: String,
    kind: String,
    size_bytes: Option<u64>,
    sha256: Option<String>,
    signed: Option<bool>,
    package_name: Option<String>,
    nvr: Option<String>,
    build_id: Option<Uuid>,
    artifact_download_url: Option<String>,
    modified_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
struct RepoMetadataEntry {
    filename: String,
    path: String,
    download_url: String,
    size_bytes: Option<u64>,
    modified_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
struct TagRepoResponse {
    tag: String,
    distro_profile_id: String,
    family: Option<DistroFamily>,
    repo_url: String,
    mirrorlist_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    public_base_url: Option<String>,
    package_count: usize,
    metadata_count: usize,
    total_size_bytes: u64,
    packages: Vec<RepoPackageEntry>,
    metadata_files: Vec<RepoMetadataEntry>,
}

fn is_repo_metadata_file(rel_path: &str, filename: &str) -> bool {
    rel_path.starts_with("repodata/")
        || filename == "APKINDEX.tar.gz"
        || filename.starts_with("APKINDEX.")
        || filename == "SHA256SUMS"
        || filename.starts_with("SHA256SUMS.")
}

fn infer_rpm_arch(filename: &str) -> Option<String> {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".src.rpm") {
        return Some("src".into());
    }
    let stem = filename.strip_suffix(".rpm")?;
    let (_, arch) = stem.rsplit_once('.')?;
    if !arch.is_empty()
        && arch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Some(arch.to_string())
    } else {
        None
    }
}

fn infer_repo_entry_arch(
    sub_segments: &[String],
    filename: &str,
    family: Option<DistroFamily>,
    matched_arch: Option<&str>,
) -> String {
    if let Some(first) = sub_segments.first()
        && sub_segments.len() >= 2
    {
        if first == "noarch" {
            return "noarch".into();
        }
        if first == "SRPMS" {
            return "src".into();
        }
        if family == Some(DistroFamily::Apk) {
            return first.clone();
        }
    }
    if filename.to_ascii_lowercase().ends_with(".src.rpm") {
        return "src".into();
    }
    if let Some(arch) = matched_arch.filter(|a| !a.trim().is_empty()) {
        return arch.to_string();
    }
    if let Some(rpm_arch) = infer_rpm_arch(filename) {
        return rpm_arch;
    }
    if let Some(first) = sub_segments.first()
        && sub_segments.len() >= 2
        && first != "Packages"
    {
        return first.clone();
    }
    String::new()
}

async fn build_tag_repo_listing(
    state: &AppState,
    tag: &TagRecord,
    family: Option<DistroFamily>,
    builds: &[BuildRecord],
    filter: &TagRepoQuery,
) -> TagRepoResponse {
    let repo_url = format_repo_href(&[tag.distro_profile_id.clone(), tag.name.clone()], true);
    let mirrorlist_url = format!("{repo_url}mirrorlist");
    let public_base_url = state
        .cfg
        .public_base_url
        .as_deref()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());

    let mut tagged_builds: Vec<&BuildRecord> = builds
        .iter()
        .filter(|b| {
            b.distro_profile_id == tag.distro_profile_id
                && b.state == BuildState::Succeeded
                && b.tags.iter().any(|t| t == &tag.name)
        })
        .collect();
    tagged_builds.sort_by(|a, b| {
        a.finished_at
            .unwrap_or(a.created_at)
            .cmp(&b.finished_at.unwrap_or(b.created_at))
    });

    let mut by_file_arch: BTreeMap<(String, String), (&BuildRecord, &BuildArtifactDto)> =
        BTreeMap::new();
    let mut by_file: BTreeMap<String, (&BuildRecord, &BuildArtifactDto)> = BTreeMap::new();
    for b in tagged_builds {
        for a in &b.artifacts {
            by_file_arch.insert((a.filename.clone(), a.arch.clone()), (b, a));
            by_file.insert(a.filename.clone(), (b, a));
        }
    }

    let prefix = format!("repo/{}/{}/", tag.distro_profile_id, tag.name);
    let keys = if is_valid_repo_segment(&tag.distro_profile_id) && is_valid_repo_segment(&tag.name)
    {
        list_repo_prefix_checked(state, &prefix)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let arch_filter = filter
        .arch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let kind_filter = filter
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let pkg_filter = filter
        .package
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let search_filter = filter
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut packages = Vec::new();
    let mut metadata_files = Vec::new();

    for key in &keys {
        let Some(rel_path) = key.strip_prefix(&prefix) else {
            continue;
        };
        if rel_path.is_empty() || rel_path.ends_with('/') {
            continue;
        }
        let sub_segments: Vec<String> = rel_path.split('/').map(ToString::to_string).collect();
        if sub_segments.is_empty()
            || sub_segments
                .iter()
                .any(|seg| seg.is_empty() || seg.starts_with('.') || !is_valid_repo_segment(seg))
        {
            continue;
        }
        let filename = sub_segments.last().cloned().unwrap_or_default();

        let mut full_segs = Vec::with_capacity(2 + sub_segments.len());
        full_segs.push(tag.distro_profile_id.clone());
        full_segs.push(tag.name.clone());
        full_segs.extend(sub_segments.iter().cloned());
        let download_url = format_repo_href(&full_segs, false);

        let (local_size, local_mtime) = state
            .store
            .resolve_local_path(key)
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| {
                let size = Some(m.len());
                let mtime = m.modified().ok().map(chrono::DateTime::<Utc>::from);
                (size, mtime)
            })
            .unwrap_or((None, None));

        if is_repo_metadata_file(rel_path, &filename) {
            metadata_files.push(RepoMetadataEntry {
                filename,
                path: rel_path.to_string(),
                download_url,
                size_bytes: local_size,
                modified_at: local_mtime,
            });
            continue;
        }

        let dir_arch_hint = if sub_segments.len() >= 2 {
            match sub_segments[0].as_str() {
                "noarch" => Some("noarch"),
                "SRPMS" => Some("src"),
                "Packages" => None,
                other if family == Some(DistroFamily::Apk) => Some(other),
                _ => None,
            }
        } else {
            None
        };

        let matched = dir_arch_hint
            .and_then(|a| by_file_arch.get(&(filename.clone(), a.to_string())).copied())
            .or_else(|| by_file.get(&filename).copied());

        let matched_build = matched.map(|(b, _)| b);
        let matched_art = matched.map(|(_, a)| a);

        let arch = infer_repo_entry_arch(
            &sub_segments,
            &filename,
            family,
            matched_art.map(|a| a.arch.as_str()),
        );
        let kind = matched_art
            .map(|a| a.kind.clone())
            .unwrap_or_else(|| classify_artifact_kind_hub(&filename).to_string());
        let size_bytes = local_size.or_else(|| matched_art.map(|a| a.size_bytes));
        let sha256 = matched_art.map(|a| a.sha256.clone());
        let signed = matched_art.map(|a| a.signed);
        let package_name = matched_build.map(|b| b.package_name.clone());
        let nvr = matched_build.map(|b| b.nvr.clone());
        let build_id = matched_build.map(|b| b.id);
        let artifact_download_url = matched_art.map(|a| a.download_url.clone());
        let modified_at = local_mtime
            .or_else(|| matched_build.and_then(|b| b.finished_at.or(Some(b.created_at))));

        if let Some(ref af) = arch_filter
            && arch.to_ascii_lowercase() != *af
        {
            continue;
        }
        if let Some(ref kf) = kind_filter
            && kind.to_ascii_lowercase() != *kf
        {
            continue;
        }
        if let Some(ref pf) = pkg_filter
            && package_name
                .as_deref()
                .map(str::to_ascii_lowercase)
                .as_deref()
                != Some(pf.as_str())
        {
            continue;
        }
        if let Some(ref sf) = search_filter {
            let haystack = format!(
                "{} {} {} {}",
                filename,
                rel_path,
                package_name.as_deref().unwrap_or(""),
                nvr.as_deref().unwrap_or("")
            )
            .to_ascii_lowercase();
            if !haystack.contains(sf.as_str()) {
                continue;
            }
        }

        packages.push(RepoPackageEntry {
            filename,
            path: rel_path.to_string(),
            download_url,
            arch,
            kind,
            size_bytes,
            sha256,
            signed,
            package_name,
            nvr,
            build_id,
            artifact_download_url,
            modified_at,
        });
    }

    packages.sort_by(|a, b| (&a.filename, &a.path).cmp(&(&b.filename, &b.path)));
    metadata_files.sort_by(|a, b| a.path.cmp(&b.path));

    let package_count = packages.len();
    let metadata_count = metadata_files.len();
    let total_size_bytes = packages.iter().filter_map(|p| p.size_bytes).sum();

    TagRepoResponse {
        tag: tag.name.clone(),
        distro_profile_id: tag.distro_profile_id.clone(),
        family,
        repo_url,
        mirrorlist_url,
        public_base_url,
        package_count,
        metadata_count,
        total_size_bytes,
        packages,
        metadata_files,
    }
}

async fn get_tag_repo(
    State(state): State<AppState>,
    Path(tag_name): Path<String>,
    Query(filter): Query<TagRepoQuery>,
) -> Result<Json<TagRepoResponse>, (StatusCode, Json<serde_json::Value>)> {
    let tag = state
        .tags
        .read()
        .await
        .iter()
        .find(|t| t.name == tag_name)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("tag '{tag_name}' not found") })),
            )
        })?;
    let family = state
        .profiles
        .read()
        .await
        .iter()
        .find(|p| p.id == tag.distro_profile_id)
        .map(|p| p.family);
    let builds = state.builds.read().await.clone();
    let listing = build_tag_repo_listing(&state, &tag, family, &builds, &filter).await;
    Ok(Json(listing))
}

async fn list_tag_repos(
    State(state): State<AppState>,
    Query(query): Query<ListTagReposQuery>,
) -> Json<serde_json::Value> {
    let mut tags = state.tags.read().await.clone();
    tags.retain(|t| {
        if !query.include_archived && query.tag.is_none() && t.archived {
            return false;
        }
        if let Some(ref d) = query.distro
            && !d.trim().is_empty()
            && t.distro_profile_id != d.trim()
        {
            return false;
        }
        if let Some(ref tn) = query.tag
            && !tn.trim().is_empty()
            && t.name != tn.trim()
        {
            return false;
        }
        true
    });
    tags.sort_by(|a, b| (&a.distro_profile_id, &a.name).cmp(&(&b.distro_profile_id, &b.name)));

    let profiles = state.profiles.read().await.clone();
    let builds = state.builds.read().await.clone();
    let filter = TagRepoQuery {
        arch: query.arch,
        kind: query.kind,
        package: query.package,
        search: query.search,
    };

    let mut repos = Vec::with_capacity(tags.len());
    for tag in &tags {
        let family = profiles
            .iter()
            .find(|p| p.id == tag.distro_profile_id)
            .map(|p| p.family);
        repos.push(build_tag_repo_listing(&state, tag, family, &builds, &filter).await);
    }

    Json(json!({
        "count": repos.len(),
        "repos": repos,
    }))
}

async fn prometheus_metrics(State(state): State<AppState>) -> Response {
    let body = render_prometheus_metrics(&state).await;
    (
        StatusCode::OK,
        [(
            http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

async fn list_mirrors(State(state): State<AppState>) -> Json<Vec<MirrorRecord>> {
    Json(state.mirrors.read().await.clone())
}

#[derive(Deserialize)]
struct UpsertMirrorReq {
    name: String,
    region: String,
    base_url: String,
    #[serde(default = "default_sync_mode")]
    sync_mode: String,
    #[serde(default = "default_true_bool")]
    enabled: bool,
}
fn default_sync_mode() -> String {
    "pull".into()
}

async fn upsert_mirror(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<UpsertMirrorReq>,
) -> Result<(StatusCode, Json<MirrorRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let rec = {
        let mut mirrors = state.mirrors.write().await;
        if let Some(existing) = mirrors.iter_mut().find(|m| m.name == req.name) {
            existing.region = req.region;
            existing.base_url = req.base_url.trim_end_matches('/').to_string();
            existing.sync_mode = req.sync_mode;
            existing.enabled = req.enabled;
            existing.clone()
        } else {
            let m = MirrorRecord {
                id: Uuid::new_v4(),
                name: req.name,
                region: req.region,
                base_url: req.base_url.trim_end_matches('/').to_string(),
                sync_mode: req.sync_mode,
                enabled: req.enabled,
                last_synced_at: None,
                last_status: "pending".into(),
                created_at: Utc::now(),
            };
            mirrors.push(m.clone());
            m
        }
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_mirror(&rec).await;
    }
    state
        .record_audit(&p.subject, "upsert_mirror", "mirror", &rec.name)
        .await;
    Ok((StatusCode::CREATED, Json(rec)))
}

async fn delete_mirror(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    state.mirrors.write().await.retain(|m| m.id != id);
    if let Some(db) = &state.db {
        let _ = db.delete_mirror(id).await;
    }
    state
        .record_audit(&p.subject, "delete_mirror", "mirror", &id.to_string())
        .await;
    Ok(StatusCode::NO_CONTENT)
}

async fn sync_mirror(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<MirrorRecord>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let mirror_name = state
        .mirrors
        .read()
        .await
        .iter()
        .find(|m| m.id == id)
        .map(|m| m.name.clone())
        .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "mirror not found" }))))?;
    let task = state
        .start_hub_task(
            "mirror_sync",
            "syncMirror",
            &p.subject,
            mirror_name.clone(),
            "hub",
            None,
            None,
            json!({ "mirror_id": id, "mirror_name": mirror_name }),
        )
        .await;
    let repo_keys = state.store.list_prefix("repo").await.unwrap_or_default();
    let updated = {
        let mut mirrors = state.mirrors.write().await;
        let Some(m) = mirrors.iter_mut().find(|m| m.id == id) else {
            state
                .fail_hub_task(task.id, "mirror not found".into(), json!({}))
                .await;
            return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "mirror not found" }))));
        };
        m.last_synced_at = Some(Utc::now());
        m.last_status = format!("synced ({} repo objects indexed)", repo_keys.len());
        m.clone()
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_mirror(&updated).await;
    }
    state
        .append_standalone_task_log(
            task.id,
            None,
            "sync",
            "system",
            format!("[mirror] synced {} ({} repo objects)", updated.name, repo_keys.len()),
        )
        .await;
    state
        .finish_hub_task(
            task.id,
            json!({
                "mirror_id": updated.id,
                "mirror_name": updated.name,
                "repo_objects": repo_keys.len(),
            }),
        )
        .await;
    state
        .record_audit(&p.subject, "sync_mirror", "mirror", &updated.name)
        .await;
    Ok(Json(updated))
}

async fn serve_mirrorlist(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((distro, tag)): Path<(String, String)>,
) -> Response {
    let mirrors = state.mirrors.read().await;
    let mut lines: Vec<String> = mirrors
        .iter()
        .filter(|m| m.enabled)
        .map(|m| format!("{}/repo/{distro}/{tag}", m.base_url.trim_end_matches('/')))
        .collect();
    if lines.is_empty() {
        let base = if let Some(pub_url) = state.cfg.public_base_url.as_deref() {
            pub_url.trim_end_matches('/').to_string()
        } else if let Some(host) = headers.get(http::header::HOST).and_then(|v| v.to_str().ok()) {
            let scheme = headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("http");
            format!("{scheme}://{host}")
        } else {
            state.cfg.internal_repo_base_url.trim_end_matches('/').to_string()
        };
        lines.push(format!("{base}/repo/{distro}/{tag}"));
    }
    (
        StatusCode::OK,
        [
            (http::header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (http::header::CACHE_CONTROL, "public, max-age=300"),
        ],
        lines.join("\n") + "\n",
    )
        .into_response()
}

// ---- Side-Tags ----

async fn list_side_tags(State(state): State<AppState>) -> Json<Vec<serde_json::Value>> {
    let tags = state.tags.read().await;
    let builds = state.builds.read().await;
    let out = tags
        .iter()
        .filter(|t| t.is_side_tag)
        .map(|t| {
            let tag_builds: Vec<&BuildRecord> =
                builds.iter().filter(|b| b.tags.contains(&t.name)).collect();
            json!({
                "id": t.id,
                "name": t.name,
                "distro_profile_id": t.distro_profile_id,
                "base_tag": t.base_tag,
                "parent_tags": t.parent_tags,
                "locked": t.locked,
                "archived": t.archived,
                "merged_at": t.merged_at,
                "description": t.description,
                "build_count": tag_builds.len(),
                "succeeded_count": tag_builds.iter().filter(|b| b.state == BuildState::Succeeded).count(),
            })
        })
        .collect();
    Json(out)
}

#[derive(Deserialize)]
struct CreateSideTagReq {
    base_tag: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: String,
}

async fn create_side_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateSideTagReq>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let base = state
        .tags
        .read()
        .await
        .iter()
        .find(|t| t.name == req.base_tag)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("base tag '{}' not found", req.base_tag) })),
            )
        })?;

    let side_name = req.name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
        let short = &Uuid::new_v4().simple().to_string()[..8];
        format!("{}-side-{short}", base.name)
    });
    if state.tags.read().await.iter().any(|t| t.name == side_name) {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({ "error": format!("tag '{side_name}' already exists") })),
        ));
    }

    let side_tag = TagRecord {
        id: Uuid::new_v4(),
        name: side_name.clone(),
        distro_profile_id: base.distro_profile_id.clone(),
        parent_tags: vec![base.name.clone()],
        locked: false,
        description: if req.description.is_empty() {
            format!("Side-tag branched from {}", base.name)
        } else {
            req.description
        },
        is_side_tag: true,
        base_tag: Some(base.name.clone()),
        merged_at: None,
        archived: false,
    };
    let target_arches = state
        .profiles
        .read()
        .await
        .iter()
        .find(|pr| pr.id == base.distro_profile_id)
        .map(|pr| pr.arches.clone())
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({
                    "error": format!("distro profile '{}' not found", base.distro_profile_id)
                })),
            )
        })?;
    let side_target = TargetRecord {
        id: Uuid::new_v4(),
        name: side_name.clone(),
        distro_profile_id: base.distro_profile_id.clone(),
        build_tag: side_name.clone(),
        dest_tag: side_name.clone(),
        enabled_arches: target_arches,
    };

    state.tags.write().await.push(side_tag.clone());
    state.targets.write().await.push(side_target.clone());
    if let Some(db) = &state.db {
        let _ = db.upsert_tag(&side_tag).await;
        let _ = db.upsert_target(&side_target).await;
    }
    state
        .record_audit(&p.subject, "create_side_tag", "side_tag", &side_name)
        .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "tag": side_tag, "target": side_target })),
    ))
}

async fn merge_side_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let side = state
        .tags
        .read()
        .await
        .iter()
        .find(|t| t.name == name && t.is_side_tag)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("side-tag '{name}' not found") })),
            )
        })?;
    if side.archived {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("side-tag '{name}' is already merged/archived") })),
        ));
    }
    let dest_tag = side
        .base_tag
        .clone()
        .or_else(|| side.parent_tags.first().cloned())
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "side-tag has no base tag to merge into" })),
            )
        })?;

    // Collect all succeeded non-scratch builds in this side-tag.
    let to_merge: Vec<BuildRecord> = state
        .builds
        .read()
        .await
        .iter()
        .filter(|b| !b.is_scratch && b.state == BuildState::Succeeded && b.tags.contains(&name))
        .cloned()
        .collect();

    let merge_task = state
        .start_hub_task(
            "merge_side_tag",
            "mergeSideTag",
            &p.subject,
            format!("{name} → {dest_tag}"),
            "hub",
            None,
            None,
            json!({
                "side_tag": name,
                "dest_tag": dest_tag,
                "build_count": to_merge.len(),
            }),
        )
        .await;
    state
        .append_standalone_task_log(
            merge_task.id,
            None,
            "merge",
            "system",
            format!("[merge] merging {} build(s) from {name} into {dest_tag}", to_merge.len()),
        )
        .await;

    // Re-index all merged artifacts into dest_tag in a single batch if present.
    let mut new_index_sha = None;
    if !to_merge.is_empty()
        && let Some(profile_dto) = state
            .profiles
            .read()
            .await
            .iter()
            .find(|pr| pr.id == side.distro_profile_id)
            .cloned()
    {
        let mut all_paths = Vec::new();
        for b in &to_merge {
            let paths = stage_artifacts_for_signing(&state, b.id, &b.artifacts).await;
            all_paths.extend(paths);
        }
        if !all_paths.is_empty() {
            let repo_root = state
                .cfg
                .data_dir
                .join("repo")
                .join(&side.distro_profile_id)
                .join(&dest_tag);
            let Some(arch) = to_merge[0]
                .arches
                .first()
                .map(String::as_str)
                .or_else(|| to_merge[0].artifacts.first().map(|a| a.arch.as_str()))
                .or_else(|| profile_dto.arches.first().map(String::as_str))
            else {
                let msg = "cannot determine target arch for side-tag merge".to_string();
                state
                    .fail_hub_task(merge_task.id, msg.clone(), json!({}))
                    .await;
                return Err((StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))));
            };
            let repo_task = state
                .start_hub_task(
                    "repo",
                    "newRepo",
                    &p.subject,
                    format!("{}/{dest_tag} ({arch})", side.distro_profile_id),
                    arch,
                    None,
                    Some(merge_task.id),
                    json!({
                        "distro_profile_id": side.distro_profile_id,
                        "tag": dest_tag,
                        "artifact_count": all_paths.len(),
                    }),
                )
                .await;
            let prefix = format!("repo/{}/{dest_tag}", side.distro_profile_id);
            match publish_tag_repo_with_store(
                &state,
                &profile_dto,
                &all_paths,
                &repo_root,
                &prefix,
                arch,
                None,
            )
            .await
            {
                Ok(res) => {
                    let snap = crate::repo_snapshot::resolve_or_refresh_snapshot(
                        &state,
                        &profile_dto.profile,
                        &dest_tag,
                        arch,
                        false,
                        false,
                    )
                    .await;
                    state
                        .append_standalone_task_log(
                            repo_task.id,
                            None,
                            "repo",
                            "system",
                            format!(
                                "[repo] indexed {} artifact(s) into {dest_tag} (snapshot={})",
                                all_paths.len(),
                                snap.id
                            ),
                        )
                        .await;
                    state
                        .finish_hub_task(
                            repo_task.id,
                            json!({
                                "index_sha256": res.index_sha256,
                                "snapshot_id": snap.id,
                                "artifact_count": all_paths.len(),
                            }),
                        )
                        .await;
                    new_index_sha = Some(res.index_sha256);
                }
                Err(e) => {
                    state
                        .fail_hub_task(repo_task.id, e.to_string(), json!({}))
                        .await;
                    state
                        .append_standalone_task_log(
                            merge_task.id,
                            None,
                            "merge",
                            "stderr",
                            format!("[merge] repo re-index failed: {e}"),
                        )
                        .await;
                }
            }
        }
    }

    let mut merged_ids = Vec::new();
    {
        let mut builds = state.builds.write().await;
        for b in builds.iter_mut() {
            if !b.is_scratch && b.state == BuildState::Succeeded && b.tags.contains(&name) {
                if !b.tags.contains(&dest_tag) {
                    b.tags.push(dest_tag.clone());
                }
                if let Some(sha) = &new_index_sha {
                    b.repo_index_sha256 = Some(sha.clone());
                }
                merged_ids.push(b.id);
                if let Some(db) = &state.db {
                    let _ = db.upsert_build(b).await;
                }
            }
        }
    }

    let updated_tag = {
        let mut tags = state.tags.write().await;
        if let Some(t) = tags.iter_mut().find(|t| t.name == name) {
            t.merged_at = Some(Utc::now());
            t.archived = true;
            t.locked = true;
            Some(t.clone())
        } else {
            None
        }
    };
    if let (Some(db), Some(t)) = (&state.db, &updated_tag) {
        let _ = db.upsert_tag(t).await;
    }
    state
        .finish_hub_task(
            merge_task.id,
            json!({
                "side_tag": name,
                "merged_into": dest_tag,
                "merged_build_count": merged_ids.len(),
                "repo_index_sha256": new_index_sha,
            }),
        )
        .await;
    state
        .record_audit(
            &p.subject,
            "merge_side_tag",
            "side_tag",
            &format!("{name}->{dest_tag}"),
        )
        .await;

    Ok(Json(json!({
        "side_tag": name,
        "merged_into": dest_tag,
        "merged_build_count": merged_ids.len(),
        "merged_build_ids": merged_ids,
        "repo_index_sha256": new_index_sha,
    })))
}

async fn delete_side_tag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let updated = {
        let mut tags = state.tags.write().await;
        let Some(t) = tags.iter_mut().find(|t| t.name == name && t.is_side_tag) else {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("side-tag '{name}' not found") })),
            ));
        };
        t.archived = true;
        t.locked = true;
        t.clone()
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_tag(&updated).await;
    }
    state
        .record_audit(&p.subject, "archive_side_tag", "side_tag", &name)
        .await;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Chain Build / DAG ----

async fn list_chains(State(state): State<AppState>) -> Json<Vec<ChainBuildRecord>> {
    Json(state.chain_builds.read().await.clone())
}

async fn get_chain(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ChainBuildRecord>, StatusCode> {
    state
        .chain_builds
        .read()
        .await
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

#[derive(Deserialize)]
struct CreateChainReq {
    name: String,
    target_name: String,
    #[serde(default)]
    continue_on_error: bool,
    nodes: Vec<ChainNodeSpec>,
}

async fn create_chain(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateChainReq>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let waves = validate_chain_dag(&req.nodes).map_err(|e| {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": e })))
    })?;
    if !state
        .targets
        .read()
        .await
        .iter()
        .any(|t| t.name == req.target_name)
    {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("target '{}' not found", req.target_name) })),
        ));
    }

    let mut nodes: Vec<ChainNodeRecord> = req
        .nodes
        .into_iter()
        .map(|n| ChainNodeRecord {
            key: n.key,
            package_name: n.package_name,
            nvr: n.nvr,
            source_uri: n.source_uri,
            source_ref: n.source_ref,
            arches: n.arches,
            build_deps: n.build_deps,
            depends_on: n.depends_on,
            build_id: None,
            state: "pending".into(),
        })
        .collect();

    // Enqueue root wave (nodes with no dependencies) immediately.
    for node in &mut nodes {
        if node.depends_on.is_empty() {
            let rec = enqueue_build(
                state.clone(),
                EnqueueBuildParams {
                    target_name: req.target_name.clone(),
                    package_name: node.package_name.clone(),
                    nvr: node.nvr.clone(),
                    source_type: SourceType::Git,
                    source_uri: node.source_uri.clone(),
                    source_ref: node.source_ref.clone(),
                    source_commit: None,
                    arches: node.arches.clone(),
                    build_deps: node.build_deps.clone(),
                    is_scratch: false,
                    compile_cache_mode: CompileCacheMode::Strict,
                    source_prep: None,
                    pinned_env: None,
                    skip_prep: false,
                    actor: p.subject.clone(),
                },
            )
            .await?;
            node.build_id = Some(rec.id);
            node.state = "queued".into();
        }
    }

    let chain = ChainBuildRecord {
        id: Uuid::new_v4(),
        name: req.name,
        target_name: req.target_name,
        state: "running".into(),
        continue_on_error: req.continue_on_error,
        nodes,
        created_by: p.subject.clone(),
        created_at: Utc::now(),
        finished_at: None,
    };
    state.chain_builds.write().await.push(chain.clone());
    if let Some(db) = &state.db {
        let _ = db.upsert_chain_build(&chain).await;
    }
    state
        .record_audit(&p.subject, "create_chain", "chain_build", &chain.id.to_string())
        .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "chain": chain, "waves": waves })),
    ))
}

async fn cancel_chain(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<ChainBuildRecord>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let updated = {
        let mut chains = state.chain_builds.write().await;
        let Some(c) = chains.iter_mut().find(|c| c.id == id) else {
            return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "chain not found" }))));
        };
        if c.state == "running" {
            c.state = "canceled".into();
            c.finished_at = Some(Utc::now());
            for n in &mut c.nodes {
                if n.state == "pending" || n.state == "queued" {
                    n.state = "canceled".into();
                }
            }
        }
        c.clone()
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_chain_build(&updated).await;
    }
    state
        .record_audit(&p.subject, "cancel_chain", "chain_build", &id.to_string())
        .await;
    Ok(Json(updated))
}

// ---- Mass Rebuild ----

async fn list_mass_rebuilds(State(state): State<AppState>) -> Json<Vec<MassRebuildRecord>> {
    Json(state.mass_rebuilds.read().await.clone())
}

async fn get_mass_rebuild(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<MassRebuildRecord>, StatusCode> {
    state
        .mass_rebuilds
        .read()
        .await
        .iter()
        .find(|m| m.id == id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

#[derive(Deserialize)]
struct CreateMassRebuildReq {
    name: String,
    target_name: String,
    #[serde(default)]
    packages: Vec<String>,
    #[serde(default = "default_wave_size")]
    wave_size: usize,
    #[serde(default)]
    use_side_tag: bool,
    #[serde(default = "default_rebuild_suffix")]
    nvr_suffix: String,
}
fn default_wave_size() -> usize {
    4
}
fn default_rebuild_suffix() -> String {
    "mass1".into()
}

fn derive_mass_rebuild_nvr(
    builds: &[BuildRecord],
    pkg_name: &str,
    distro_profile_id: &str,
    suffix: &str,
) -> String {
    if let Some(latest) = builds
        .iter()
        .filter(|b| {
            b.package_name == pkg_name
                && b.distro_profile_id == distro_profile_id
                && b.state == BuildState::Succeeded
        })
        .max_by_key(|b| b.created_at)
    {
        format!("{}.{suffix}", latest.nvr)
    } else {
        format!("{pkg_name}-0.0.0-{suffix}")
    }
}

async fn create_mass_rebuild(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateMassRebuildReq>,
) -> Result<(StatusCode, Json<MassRebuildRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let target = state
        .targets
        .read()
        .await
        .iter()
        .find(|t| t.name == req.target_name)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("target '{}' not found", req.target_name) })),
            )
        })?;

    // Discover packages from request or from tag_packages allowlist for target.dest_tag.
    let pkg_names: Vec<String> = if !req.packages.is_empty() {
        req.packages
    } else {
        state
            .tag_packages
            .read()
            .await
            .iter()
            .filter(|tp| !tp.blocked && (tp.tag_name == target.dest_tag || tp.tag_name == target.build_tag))
            .map(|tp| tp.package_name.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    if pkg_names.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "no packages found for mass rebuild" })),
        ));
    }

    // Validate all selected packages have registered upstream source URIs before mutating state.
    let all_pkgs = state.packages.read().await.clone();
    let missing_uri: Vec<String> = pkg_names
        .iter()
        .filter(|name| {
            all_pkgs
                .iter()
                .find(|x| &x.name == *name)
                .map(|x| x.upstream_repo_url.trim().is_empty())
                .unwrap_or(true)
        })
        .cloned()
        .collect();
    if !missing_uri.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": format!(
                    "packages missing registered upstream_repo_url: {}",
                    missing_uri.join(", ")
                ),
                "missing_packages": missing_uri,
            })),
        ));
    }

    // Optionally create an isolated side-tag for this mass rebuild.
    let (effective_target, side_tag_name) = if req.use_side_tag {
        let short = &Uuid::new_v4().simple().to_string()[..6];
        let st_name = format!("{}-mass-{short}", target.dest_tag);
        let st = TagRecord {
            id: Uuid::new_v4(),
            name: st_name.clone(),
            distro_profile_id: target.distro_profile_id.clone(),
            parent_tags: vec![target.dest_tag.clone()],
            locked: false,
            description: format!("Mass rebuild side-tag for {}", req.name),
            is_side_tag: true,
            base_tag: Some(target.dest_tag.clone()),
            merged_at: None,
            archived: false,
        };
        let st_target = TargetRecord {
            id: Uuid::new_v4(),
            name: st_name.clone(),
            distro_profile_id: target.distro_profile_id.clone(),
            build_tag: st_name.clone(),
            dest_tag: st_name.clone(),
            enabled_arches: target.enabled_arches.clone(),
        };
        state.tags.write().await.push(st.clone());
        state.targets.write().await.push(st_target.clone());
        if let Some(db) = &state.db {
            let _ = db.upsert_tag(&st).await;
            let _ = db.upsert_target(&st_target).await;
        }
        (st_name.clone(), Some(st_name))
    } else {
        (target.name.clone(), None)
    };

    let chunk_size = req.wave_size.max(1);
    let mut waves = Vec::new();
    for (idx, chunk) in pkg_names.chunks(chunk_size).enumerate() {
        waves.push(MassRebuildWave {
            wave_index: idx,
            packages: chunk.to_vec(),
            build_ids: Vec::new(),
            state: "pending".into(),
        });
    }

    // Enqueue Wave 0 immediately.
    let existing_builds = state.builds.read().await.clone();
    if let Some(first_wave) = waves.first_mut() {
        first_wave.state = "running".into();
        for pkg_name in &first_wave.packages {
            let pkg_meta = all_pkgs.iter().find(|x| &x.name == pkg_name);
            let source_uri = pkg_meta
                .map(|x| x.upstream_repo_url.clone())
                .filter(|u| !u.trim().is_empty())
                .ok_or_else(|| {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({
                            "error": format!("package '{pkg_name}' has no registered upstream_repo_url")
                        })),
                    )
                })?;
            let source_ref = pkg_meta
                .map(|x| x.default_ref.clone())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "main".into());
            let nvr = derive_mass_rebuild_nvr(
                &existing_builds,
                pkg_name,
                &target.distro_profile_id,
                &req.nvr_suffix,
            );
            let rec = enqueue_build(
                state.clone(),
                EnqueueBuildParams {
                    target_name: effective_target.clone(),
                    package_name: pkg_name.clone(),
                    nvr,
                    source_type: SourceType::Rebuild,
                    source_uri,
                    source_ref,
                    source_commit: None,
                    arches: vec![],
                    build_deps: vec![],
                    is_scratch: true,
                    compile_cache_mode: CompileCacheMode::Strict,
                    source_prep: None,
                    pinned_env: None,
                    skip_prep: false,
                    actor: p.subject.clone(),
                },
            )
            .await?;
            first_wave.build_ids.push(rec.id);
        }
    }

    let mr = MassRebuildRecord {
        id: Uuid::new_v4(),
        name: req.name,
        target_name: effective_target,
        side_tag: side_tag_name,
        state: "running".into(),
        waves,
        total_packages: pkg_names.len(),
        succeeded_packages: 0,
        failed_packages: 0,
        created_by: p.subject.clone(),
        created_at: Utc::now(),
        finished_at: None,
    };
    state.mass_rebuilds.write().await.push(mr.clone());
    if let Some(db) = &state.db {
        let _ = db.upsert_mass_rebuild(&mr).await;
    }
    state
        .record_audit(&p.subject, "create_mass_rebuild", "mass_rebuild", &mr.id.to_string())
        .await;
    Ok((StatusCode::CREATED, Json(mr)))
}

async fn cancel_mass_rebuild(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<MassRebuildRecord>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let updated = {
        let mut mrs = state.mass_rebuilds.write().await;
        let Some(m) = mrs.iter_mut().find(|m| m.id == id) else {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "mass rebuild not found" })),
            ));
        };
        if m.state == "running" {
            m.state = "canceled".into();
            m.finished_at = Some(Utc::now());
            for w in &mut m.waves {
                if w.state == "pending" || w.state == "running" {
                    w.state = "canceled".into();
                }
            }
        }
        m.clone()
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_mass_rebuild(&updated).await;
    }
    state
        .record_audit(&p.subject, "cancel_mass_rebuild", "mass_rebuild", &id.to_string())
        .await;
    Ok(Json(updated))
}

async fn emit_webhook_commit_status(
    state: AppState,
    build: &BuildRecord,
    status: CommitStatusState,
    description: String,
) {
    let Some(commit_sha) = build.source_commit.as_deref() else {
        return;
    };
    let build_repo = normalize_repo_url(&build.source_uri);
    let matching_hooks: Vec<WebhookRecord> = state
        .webhooks
        .read()
        .await
        .iter()
        .filter(|w| {
            w.enabled
                && w.status_token
                    .as_deref()
                    .is_some_and(|t| !t.trim().is_empty())
                && normalize_repo_url(&w.repo_url) == build_repo
        })
        .cloned()
        .collect();
    if matching_hooks.is_empty() {
        return;
    }
    let context = format!("buildit/{}", build.distro_profile_id);
    let base_url = state
        .cfg
        .public_base_url
        .as_deref()
        .unwrap_or(&state.cfg.internal_repo_base_url)
        .trim_end_matches('/');
    let target_url = format!("{base_url}/#/builds/{}", build.id);
    for hook in matching_hooks {
        let Some(tok) = hook.status_token.as_deref() else {
            continue;
        };
        let Some(req) = build_commit_status_request_for_state(
            &hook.provider,
            &hook.repo_url,
            hook.api_base_url.as_deref(),
            commit_sha,
            tok,
            status,
            &context,
            &description,
            &target_url,
        ) else {
            continue;
        };
        let proxy = state.cfg.proxy.clone();
        let state_bg = state.clone();
        let hook_id = hook.id;
        let provider = hook.provider.clone();
        let build_id = build.id;
        tokio::spawn(async move {
            if let Err(err) = send_commit_status(req, &proxy).await {
                tracing::warn!(
                    webhook_id = %hook_id,
                    provider = %provider,
                    build_id = %build_id,
                    error = %err,
                    "webhook commit status write-back failed"
                );
                state_bg
                    .record_audit(
                        &format!("webhook:{provider}"),
                        "webhook_status_failed",
                        "build",
                        &build_id.to_string(),
                    )
                    .await;
            }
        });
    }
}

/// Called whenever a build transitions to Succeeded or Failed to advance
/// any parent Chain Build DAGs or Mass Rebuild waves.
async fn on_build_terminal(state: AppState, build_id: Uuid, succeeded: bool) {
    // 0. Webhook commit/PR status write-back (best-effort async)
    if let Some(build) = state.builds.read().await.iter().find(|b| b.id == build_id).cloned() {
        let status = if succeeded {
            CommitStatusState::Success
        } else {
            CommitStatusState::Failure
        };
        let desc = if succeeded {
            format!("Build {} succeeded", build.nvr)
        } else {
            format!(
                "Build {} failed: {}",
                build.nvr,
                build.error_summary.as_deref().unwrap_or("see logs")
            )
        };
        emit_webhook_commit_status(state.clone(), &build, status, desc).await;
    }

    // 1. Advance Chain Builds
    let to_enqueue: Vec<(Uuid, usize, String, ChainNodeRecord, String)> = {
        let mut chains = state.chain_builds.write().await;
        let mut ready_items = Vec::new();
        for c in chains.iter_mut() {
            let ready_indices = advance_chain_on_build_finish(c, build_id, succeeded);
            for idx in ready_indices {
                ready_items.push((
                    c.id,
                    idx,
                    c.target_name.clone(),
                    c.nodes[idx].clone(),
                    c.created_by.clone(),
                ));
            }
        }
        ready_items
    };

    for (chain_id, node_idx, target_name, node, actor) in to_enqueue {
        if let Ok(rec) = enqueue_build(
            state.clone(),
            EnqueueBuildParams {
                target_name,
                package_name: node.package_name,
                nvr: node.nvr,
                source_type: SourceType::Git,
                source_uri: node.source_uri,
                source_ref: node.source_ref,
                source_commit: None,
                arches: node.arches,
                build_deps: node.build_deps,
                is_scratch: false,
                compile_cache_mode: CompileCacheMode::Strict,
                source_prep: None,
                pinned_env: None,
                skip_prep: false,
                actor,
            },
        )
        .await
        {
            let mut chains = state.chain_builds.write().await;
            if let Some(c) = chains.iter_mut().find(|c| c.id == chain_id) {
                c.nodes[node_idx].build_id = Some(rec.id);
                c.nodes[node_idx].state = "queued".into();
            }
        }
    }
    if let Some(db) = &state.db {
        let chains = state.chain_builds.read().await.clone();
        for c in &chains {
            if c.nodes.iter().any(|n| n.build_id == Some(build_id)) {
                let _ = db.upsert_chain_build(c).await;
            }
        }
    }

    // 2. Advance Mass Rebuilds
    let builds_snapshot = state.builds.read().await.clone();
    let next_wave_jobs: Vec<(Uuid, usize, String, Vec<String>, String)> = {
        let mut mrs = state.mass_rebuilds.write().await;
        let mut jobs = Vec::new();
        for m in mrs.iter_mut() {
            if m.state != "running" {
                continue;
            }
            let touches = m.waves.iter().any(|w| w.build_ids.contains(&build_id));
            if !touches {
                continue;
            }
            if succeeded {
                m.succeeded_packages += 1;
            } else {
                m.failed_packages += 1;
            }
            let wave_count = m.waves.len();
            let mut next_to_start = None;
            for (idx, w) in m.waves.iter_mut().enumerate() {
                if w.state == "running" {
                    let all_done = w.build_ids.iter().all(|bid| {
                        builds_snapshot
                            .iter()
                            .find(|b| b.id == *bid)
                            .is_some_and(|b| b.state.is_terminal())
                    });
                    if all_done {
                        let any_fail = w.build_ids.iter().any(|bid| {
                            builds_snapshot
                                .iter()
                                .find(|b| b.id == *bid)
                                .is_some_and(|b| b.state == BuildState::Failed)
                        });
                        w.state = if any_fail { "failed".into() } else { "succeeded".into() };
                        if idx + 1 < wave_count {
                            next_to_start = Some(idx + 1);
                        }
                    }
                }
            }
            if let Some(next_idx) = next_to_start {
                m.waves[next_idx].state = "running".into();
                jobs.push((
                    m.id,
                    next_idx,
                    m.target_name.clone(),
                    m.waves[next_idx].packages.clone(),
                    m.created_by.clone(),
                ));
            } else if m.waves.iter().all(|w| w.state != "pending" && w.state != "running") {
                m.state = if m.failed_packages > 0 {
                    "failed".into()
                } else {
                    "succeeded".into()
                };
                m.finished_at = Some(Utc::now());
            }
        }
        jobs
    };

    for (mr_id, wave_idx, target_name, pkgs, actor) in next_wave_jobs {
        let all_pkgs = state.packages.read().await.clone();
        let all_builds = state.builds.read().await.clone();
        let distro_id = state
            .targets
            .read()
            .await
            .iter()
            .find(|t| t.name == target_name)
            .map(|t| t.distro_profile_id.clone())
            .unwrap_or_default();
        let mut new_ids = Vec::new();
        let mut skipped_missing = 0usize;
        for pkg_name in pkgs {
            let pkg_meta = all_pkgs.iter().find(|x| x.name == pkg_name);
            let Some(source_uri) = pkg_meta
                .map(|x| x.upstream_repo_url.clone())
                .filter(|u| !u.trim().is_empty())
            else {
                tracing::warn!(
                    mass_rebuild_id = %mr_id,
                    package = %pkg_name,
                    "skipping mass rebuild package with no registered upstream_repo_url"
                );
                skipped_missing += 1;
                continue;
            };
            let source_ref = pkg_meta
                .map(|x| x.default_ref.clone())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "main".into());
            let suffix = format!("mass-w{wave_idx}");
            let nvr = derive_mass_rebuild_nvr(&all_builds, &pkg_name, &distro_id, &suffix);
            if let Ok(rec) = enqueue_build(
                state.clone(),
                EnqueueBuildParams {
                    target_name: target_name.clone(),
                    package_name: pkg_name.clone(),
                    nvr,
                    source_type: SourceType::Rebuild,
                    source_uri,
                    source_ref,
                    source_commit: None,
                    arches: vec![],
                    build_deps: vec![],
                    is_scratch: true,
                    compile_cache_mode: CompileCacheMode::Strict,
                    source_prep: None,
                    pinned_env: None,
                    skip_prep: false,
                    actor: actor.clone(),
                },
            )
            .await
            {
                new_ids.push(rec.id);
            }
        }
        let mut mrs = state.mass_rebuilds.write().await;
        if let Some(m) = mrs.iter_mut().find(|m| m.id == mr_id) {
            m.failed_packages += skipped_missing;
            m.waves[wave_idx].build_ids = new_ids;
        }
    }
    if let Some(db) = &state.db {
        let mrs = state.mass_rebuilds.read().await.clone();
        for m in &mrs {
            if m.waves.iter().any(|w| w.build_ids.contains(&build_id)) {
                let _ = db.upsert_mass_rebuild(m).await;
            }
        }
    }
}

#[derive(Serialize)]
#[derive(Deserialize, Default)]
struct RepoSnapshotQuery {
    distro: Option<String>,
    arch: Option<String>,
    tag: Option<String>,
}

async fn list_repo_snapshots(
    State(state): State<AppState>,
    Query(q): Query<RepoSnapshotQuery>,
) -> Json<serde_json::Value> {
    let snaps = state.repo_snapshots.read().await;
    let mut filtered: Vec<_> = snaps
        .iter()
        .filter(|s| q.distro.as_ref().is_none_or(|d| &s.distro_profile_id == d))
        .filter(|s| q.arch.as_ref().is_none_or(|a| &s.arch == a))
        .filter(|s| q.tag.as_ref().is_none_or(|t| &s.tag_name == t))
        .cloned()
        .collect();
    filtered.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Json(json!({ "snapshots": filtered }))
}

#[derive(Deserialize, Default)]
struct RefreshRepoSnapshotReq {
    distro_profile_id: Option<String>,
    tag_name: Option<String>,
    arch: Option<String>,
    #[serde(default)]
    force_pinned: bool,
}

async fn refresh_repo_snapshots(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<RefreshRepoSnapshotReq>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let req = body.map(|b| b.0).unwrap_or_default();
    let refresh_label = match (&req.distro_profile_id, &req.tag_name, &req.arch) {
        (Some(d), Some(t), Some(a)) => format!("{d}/{t} ({a})"),
        (Some(d), Some(t), None) => format!("{d}/{t}"),
        (Some(d), None, Some(a)) => format!("{d} ({a})"),
        (Some(d), None, None) => d.clone(),
        _ => "all profiles".into(),
    };
    let refresh_task = state
        .start_hub_task(
            "repo_refresh",
            "refreshSnapshot",
            &p.subject,
            refresh_label,
            req.arch.as_deref().unwrap_or("hub"),
            None,
            None,
            json!({
                "distro_profile_id": req.distro_profile_id,
                "tag_name": req.tag_name,
                "arch": req.arch,
                "force_pinned": req.force_pinned,
            }),
        )
        .await;
    let profiles = state.profiles.read().await.clone();
    let targets = state.targets.read().await.clone();
    let mut refreshed = Vec::new();

    for pdto in &profiles {
        if let Some(ref filter_distro) = req.distro_profile_id
            && &pdto.id != filter_distro
        {
            continue;
        }
        let tag_name = req.tag_name.clone().unwrap_or_else(|| {
            targets
                .iter()
                .find(|t| t.distro_profile_id == pdto.id)
                .map(|t| t.build_tag.clone())
                .unwrap_or_else(|| format!("{}-build", pdto.id))
        });
        for arch in &pdto.arches {
            if let Some(ref filter_arch) = req.arch
                && arch != filter_arch
            {
                continue;
            }
            let snap = crate::repo_snapshot::resolve_or_refresh_snapshot(
                &state,
                &pdto.profile,
                &tag_name,
                arch,
                true,
                req.force_pinned,
            )
            .await;
            state
                .append_standalone_task_log(
                    refresh_task.id,
                    None,
                    "probe",
                    "system",
                    format!(
                        "[probe] profile={} tag={} arch={} snapshot={}",
                        pdto.id, tag_name, arch, snap.id
                    ),
                )
                .await;
            refreshed.push(snap);
        }
    }
    state
        .finish_hub_task(
            refresh_task.id,
            json!({
                "refreshed": refreshed.len(),
                "lazy_base_build": true,
            }),
        )
        .await;
    state
        .record_audit(
            &p.subject,
            "refresh_repo_snapshots",
            "repo_snapshot",
            &format!("count={}", refreshed.len()),
        )
        .await;
    Ok(Json(json!({
        "refreshed": refreshed.len(),
        "lazy_base_build": true,
        "snapshots": refreshed,
    })))
}

async fn list_env_image_packages(
    State(state): State<AppState>,
    Path(env_key): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let envs = state.env_images.read().await;
    let Some(img) = envs.iter().find(|e| e.env_key == env_key) else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("env image '{env_key}' not found") })),
        ));
    };
    Ok(Json(json!({
        "env_key": img.env_key,
        "layer_kind": img.layer_kind,
        "distro_profile_id": img.distro_profile_id,
        "arch": img.arch,
        "repo_snapshot_id": img.repo_snapshot_id,
        "count": img.installed_packages.len(),
        "installed_packages": img.installed_packages,
    })))
}

#[derive(Deserialize, Default)]
struct ImpactedBuildsQuery {
    version: Option<String>,
    release: Option<String>,
    arch: Option<String>,
    distro: Option<String>,
}

async fn list_impacted_builds(
    State(state): State<AppState>,
    Path(pkg_name): Path<String>,
    Query(q): Query<ImpactedBuildsQuery>,
) -> Json<serde_json::Value> {
    let envs = state.env_images.read().await.clone();
    let mut builds = state.builds.read().await.clone();
    builds.sort_by(|a, b| b.created_at.cmp(&a.created_at));

    let mut matched_env_keys: std::collections::HashMap<
        String,
        (EnvLayerKind, Vec<buildit_core::InstalledPackage>),
    > = std::collections::HashMap::new();
    for env in &envs {
        if q.distro
            .as_ref()
            .is_some_and(|d| &env.distro_profile_id != d)
        {
            continue;
        }
        let hits: Vec<_> = env
            .installed_packages
            .iter()
            .filter(|p| p.name == pkg_name)
            .filter(|p| q.version.as_ref().is_none_or(|v| &p.version == v))
            .filter(|p| {
                q.release
                    .as_ref()
                    .is_none_or(|r| p.release.as_deref() == Some(r.as_str()))
            })
            .filter(|p| {
                q.arch
                    .as_ref()
                    .is_none_or(|a| p.arch.as_deref() == Some(a.as_str()))
            })
            .cloned()
            .collect();
        if !hits.is_empty() {
            matched_env_keys.insert(env.env_key.clone(), (env.layer_kind, hits));
        }
    }

    let mut impacted = Vec::new();
    for b in &builds {
        if q.distro
            .as_ref()
            .is_some_and(|d| &b.distro_profile_id != d)
        {
            continue;
        }
        let mut matched_pkgs: Vec<buildit_core::InstalledPackage> = Vec::new();
        let mut matched_layers: Vec<&'static str> = Vec::new();

        if let Some(m) = &b.manifest {
            if let Some((lk, pkgs)) = matched_env_keys.get(&m.env_key) {
                matched_pkgs.extend(pkgs.clone());
                matched_layers.push(match lk {
                    EnvLayerKind::Base => "base",
                    EnvLayerKind::Buildroot => "buildroot",
                });
            }
            if let Some((lk, pkgs)) = matched_env_keys.get(&m.base_env_key) {
                for p in pkgs {
                    if !matched_pkgs.contains(p) {
                        matched_pkgs.push(p.clone());
                    }
                }
                let layer = match lk {
                    EnvLayerKind::Base => "base",
                    EnvLayerKind::Buildroot => "buildroot",
                };
                if !matched_layers.contains(&layer) {
                    matched_layers.push(layer);
                }
            }
            if matched_pkgs.is_empty() {
                for p in m
                    .installed_packages
                    .iter()
                    .chain(m.base_installed_packages.iter())
                {
                    if p.name == pkg_name
                        && q.version.as_ref().is_none_or(|v| &p.version == v)
                        && q.release
                            .as_ref()
                            .is_none_or(|r| p.release.as_deref() == Some(r.as_str()))
                        && q.arch
                            .as_ref()
                            .is_none_or(|a| p.arch.as_deref() == Some(a.as_str()))
                        && !matched_pkgs.contains(p)
                    {
                        matched_pkgs.push(p.clone());
                    }
                }
                if !matched_pkgs.is_empty() {
                    matched_layers.push("manifest");
                }
            }
        }

        if !matched_pkgs.is_empty() {
            impacted.push(json!({
                "build_id": b.id,
                "package_name": b.package_name,
                "nvr": b.nvr,
                "distro_profile_id": b.distro_profile_id,
                "target_name": b.target_name,
                "state": b.state,
                "env_key": b.env_key,
                "matched_layers": matched_layers,
                "matched_packages": matched_pkgs,
                "created_at": b.created_at,
            }));
        }
    }

    Json(json!({
        "query": {
            "package": pkg_name,
            "version": q.version,
            "release": q.release,
            "arch": q.arch,
            "distro": q.distro,
        },
        "count": impacted.len(),
        "impacted_builds": impacted,
    }))
}

// ---- Unified Koji-style Tasks API ----

#[derive(Debug, Default, Deserialize)]
struct ListTasksQuery {
    state: Option<String>,
    kind: Option<String>,
    method: Option<String>,
    arch: Option<String>,
    owner: Option<String>,
    worker: Option<String>,
    build_id: Option<Uuid>,
    parent_task_id: Option<Uuid>,
    q: Option<String>,
    limit: Option<usize>,
}

fn task_state_rank(state: &str) -> u8 {
    match state {
        "running" => 0,
        "leased" => 1,
        "queued" => 2,
        // Keep all terminal states in one chronological bucket (newest first).
        "succeeded" | "failed" | "canceled" => 3,
        _ => 4,
    }
}

fn task_to_dto(
    t: &BuildTaskRecord,
    workers: &[WorkerRecord],
    builds: &[BuildRecord],
    child_count: usize,
) -> serde_json::Value {
    let worker_name = t
        .worker_id
        .and_then(|wid| workers.iter().find(|w| w.id == wid).map(|w| w.name.clone()));
    let build = t
        .build_id
        .and_then(|bid| builds.iter().find(|b| b.id == bid));
    let start = t.started_at.unwrap_or(t.created_at);
    let effective_finished = if t.is_terminal() {
        t.finished_at.or_else(|| build.and_then(|b| b.finished_at))
    } else {
        None
    };
    let duration_ms = if t.is_terminal() {
        effective_finished.map(|end| (end - start).num_milliseconds().max(0))
    } else {
        Some((Utc::now() - start).num_milliseconds().max(0))
    };
    let label = if !t.label.is_empty() {
        t.label.clone()
    } else if let Some(b) = build {
        format!("{} ({})", b.nvr, t.arch)
    } else {
        format!("{} ({})", t.method, t.arch)
    };
    json!({
        "id": t.id,
        "build_id": t.build_id,
        "parent_task_id": t.parent_task_id,
        "kind": t.kind,
        "method": t.method,
        "owner": t.owner,
        "label": label,
        "stage": t.stage,
        "arch": t.arch,
        "state": t.state,
        "worker_id": t.worker_id,
        "worker_name": worker_name,
        "lease_expires_at": t.lease_expires_at,
        "build_nvr": build.map(|b| b.nvr.clone()),
        "package_name": build.map(|b| b.package_name.clone()),
        "target_name": build.map(|b| b.target_name.clone()),
        "distro_profile_id": build.map(|b| b.distro_profile_id.clone()),
        "child_count": child_count,
        "duration_ms": duration_ms,
        "error_message": t.error_message,
        "payload_json": t.payload_json,
        "result_json": t.result_json,
        "created_at": t.created_at,
        "started_at": t.started_at,
        "finished_at": effective_finished,
    })
}

async fn list_tasks(
    State(state): State<AppState>,
    Query(q): Query<ListTasksQuery>,
) -> Json<serde_json::Value> {
    let tasks = state.tasks.read().await;
    let workers = state.workers.read().await;
    let builds = state.builds.read().await;

    let mut child_counts: std::collections::HashMap<Uuid, usize> = std::collections::HashMap::new();
    for t in tasks.iter() {
        if let Some(pid) = t.parent_task_id {
            *child_counts.entry(pid).or_default() += 1;
        }
    }

    let mut counts_running = 0usize;
    let mut counts_leased = 0usize;
    let mut counts_queued = 0usize;
    let mut counts_failed = 0usize;
    let mut counts_succeeded = 0usize;
    let mut counts_canceled = 0usize;
    for t in tasks.iter() {
        match t.state.as_str() {
            "running" => counts_running += 1,
            "leased" => counts_leased += 1,
            "queued" => counts_queued += 1,
            "failed" => counts_failed += 1,
            "succeeded" => counts_succeeded += 1,
            "canceled" => counts_canceled += 1,
            _ => {}
        }
    }

    let needle = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let mut filtered: Vec<&BuildTaskRecord> = tasks
        .iter()
        .filter(|t| {
            if let Some(ref st) = q.state
                && !st.is_empty()
            {
                if st == "active" {
                    if t.is_terminal() {
                        return false;
                    }
                } else if t.state != *st {
                    return false;
                }
            }
            if let Some(ref k) = q.kind
                && !k.is_empty()
                && !k.split(',').any(|item| item.trim() == t.kind)
            {
                return false;
            }
            if let Some(ref m) = q.method
                && !m.is_empty()
                && t.method != *m
            {
                return false;
            }
            if let Some(ref a) = q.arch
                && !a.is_empty()
                && t.arch != *a
            {
                return false;
            }
            if let Some(ref o) = q.owner
                && !o.is_empty()
                && t.owner != *o
            {
                return false;
            }
            if let Some(bid) = q.build_id
                && t.build_id != Some(bid)
            {
                return false;
            }
            if let Some(pid) = q.parent_task_id
                && t.parent_task_id != Some(pid)
            {
                return false;
            }
            if let Some(ref wq) = q.worker
                && !wq.is_empty()
            {
                let matches_worker = t
                    .worker_id
                    .and_then(|wid| workers.iter().find(|w| w.id == wid))
                    .is_some_and(|w| w.name == *wq || w.id.to_string() == *wq);
                if !matches_worker && !(*wq == "hub" && t.worker_id.is_none()) {
                    return false;
                }
            }
            if let Some(ref s) = needle {
                let build_nvr = t
                    .build_id
                    .and_then(|bid| builds.iter().find(|b| b.id == bid))
                    .map(|b| b.nvr.as_str())
                    .unwrap_or("");
                let hay = format!(
                    "{} {} {} {} {} {} {} {}",
                    t.id,
                    t.method,
                    t.kind,
                    t.label,
                    t.owner,
                    t.arch,
                    build_nvr,
                    t.error_message.as_deref().unwrap_or("")
                )
                .to_lowercase();
                if !hay.contains(s) {
                    return false;
                }
            }
            true
        })
        .collect();

    // Active tasks pinned first, then newest first.
    filtered.sort_by(|a, b| {
        task_state_rank(&a.state)
            .cmp(&task_state_rank(&b.state))
            .then_with(|| b.created_at.cmp(&a.created_at))
    });

    let total = filtered.len();
    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    let items: Vec<serde_json::Value> = filtered
        .into_iter()
        .take(limit)
        .map(|t| {
            let children = child_counts.get(&t.id).copied().unwrap_or(0);
            task_to_dto(t, &workers, &builds, children)
        })
        .collect();

    Json(json!({
        "tasks": items,
        "total": total,
        "counts": {
            "active": counts_running + counts_leased + counts_queued,
            "running": counts_running,
            "leased": counts_leased,
            "queued": counts_queued,
            "failed": counts_failed,
            "succeeded": counts_succeeded,
            "canceled": counts_canceled,
            "all": tasks.len(),
        },
    }))
}

async fn get_task(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let tasks = state.tasks.read().await;
    let workers = state.workers.read().await;
    let builds = state.builds.read().await;
    let Some(task) = tasks.iter().find(|t| t.id == task_id) else {
        return Err(StatusCode::NOT_FOUND);
    };
    let children_vec: Vec<&BuildTaskRecord> = tasks
        .iter()
        .filter(|t| t.parent_task_id == Some(task_id))
        .collect();
    let mut children_sorted = children_vec;
    children_sorted.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let children: Vec<serde_json::Value> = children_sorted
        .into_iter()
        .map(|c| {
            let grand = tasks.iter().filter(|g| g.parent_task_id == Some(c.id)).count();
            task_to_dto(c, &workers, &builds, grand)
        })
        .collect();
    let parent = task
        .parent_task_id
        .and_then(|pid| tasks.iter().find(|t| t.id == pid))
        .map(|p| {
            let c = tasks.iter().filter(|x| x.parent_task_id == Some(p.id)).count();
            task_to_dto(p, &workers, &builds, c)
        });
    let dto = task_to_dto(task, &workers, &builds, children.len());
    drop(tasks);
    drop(workers);
    drop(builds);

    let logs = if let Some(bid) = dto["build_id"].as_str().and_then(|s| Uuid::parse_str(s).ok()) {
        let task_specific = state.load_or_get_task_logs(task_id).await;
        if task_specific.is_empty() {
            state.load_or_get_build_logs(bid).await
        } else {
            task_specific
        }
    } else {
        state.load_or_get_task_logs(task_id).await
    };

    Ok(Json(json!({
        "task": dto,
        "parent": parent,
        "children": children,
        "logs": logs,
    })))
}

async fn get_task_logs(
    State(state): State<AppState>,
    Path(task_id): Path<Uuid>,
) -> Result<Json<Vec<buildit_core::LogEntry>>, StatusCode> {
    let build_id_opt = state
        .tasks
        .read()
        .await
        .iter()
        .find(|t| t.id == task_id)
        .map(|t| t.build_id)
        .ok_or(StatusCode::NOT_FOUND)?;
    let task_specific = state.load_or_get_task_logs(task_id).await;
    if !task_specific.is_empty() {
        return Ok(Json(task_specific));
    }
    if let Some(bid) = build_id_opt {
        return Ok(Json(state.load_or_get_build_logs(bid).await));
    }
    Ok(Json(Vec::new()))
}

async fn cancel_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let (build_id_opt, is_worker_build, is_term) = state
        .tasks
        .read()
        .await
        .iter()
        .find(|t| t.id == task_id)
        .map(|t| (t.build_id, t.is_worker_build_task(), t.is_terminal()))
        .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "task not found" }))))?;

    if is_term {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "task is already in a terminal state" })),
        ));
    }

    if is_worker_build
        && let Some(bid) = build_id_opt
    {
        let _ = cancel_build(State(state.clone()), Path(bid))
            .await
            .map_err(|sc| (sc, Json(json!({ "error": "build not found" }))))?;
        let task = state
            .tasks
            .read()
            .await
            .iter()
            .find(|t| t.id == task_id)
            .cloned();
        let workers = state.workers.read().await;
        let builds = state.builds.read().await;
        let dto = task.map(|t| task_to_dto(&t, &workers, &builds, 0));
        return Ok(Json(json!({ "task": dto })));
    }

    let updated = {
        let now = Utc::now();
        let mut tasks = state.tasks.write().await;
        let t = tasks
            .iter_mut()
            .find(|t| t.id == task_id)
            .ok_or((StatusCode::NOT_FOUND, Json(json!({ "error": "task not found" }))))?;
        t.state = "canceled".into();
        t.stage = Some("canceled".into());
        t.finished_at = Some(now);
        t.clone()
    };
    if let Some(db) = &state.db {
        let _ = db.upsert_task(&updated).await;
    }
    state
        .record_audit(&p.subject, "cancel_task", "task", &task_id.to_string())
        .await;
    let workers = state.workers.read().await;
    let builds = state.builds.read().await;
    Ok(Json(json!({ "task": task_to_dto(&updated, &workers, &builds, 0) })))
}

#[allow(dead_code)]
struct ErrorResp {
    error: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::HubConfig;

    fn test_state(auth_required: bool) -> AppState {
        test_state_with_max_upload_mb(auth_required, 512)
    }

    fn test_state_with_max_upload_mb(auth_required: bool, max_upload_mb: u64) -> AppState {
        AppState::bootstrap(
            PathBuf::from("../../profiles"),
            HubConfig {
                registry: "127.0.0.1:5000".into(),
                registry_insecure: false,
                data_dir: std::env::temp_dir().join(format!("buildit-hub-test-{}", Uuid::new_v4())),
                signer: buildit_core::SignerFileConfig {
                    public_keys_dir: PathBuf::from("../../.dev-secrets"),
                    secrets_dir: Some(PathBuf::from("../../.dev-secrets")),
                    ..Default::default()
                },
                runtime: buildit_core::RuntimeConfig::default(),
                internal_repo_base_url: "http://hub.internal.example:8080".into(),
                public_base_url: Some("https://buildit.example.com".into()),
                auth_required,
                real_workers: true,
                s3: None,
                oidc: None,
                sso_user_header: None,
                sso_groups_header: "x-forwarded-groups".into(),
                task_lease_secs: 1800,
                worker_stale_after_secs: 120,
                max_upload_mb,
                proxy: buildit_core::ProxyConfig::default(),
            },
            "bi_test_admin".into(),
            None,
        )
    }

    #[test]
    fn router_builds_without_route_syntax_panics() {
        let _router = build_router(test_state(false));
    }

    #[tokio::test]
    async fn bootstrap_starts_clean_without_hardcoded_seed_data() {
        let state = test_state(false);
        assert!(state.tags.read().await.is_empty());
        assert!(state.targets.read().await.is_empty());
        assert!(state.packages.read().await.is_empty());
        assert!(state.tag_packages.read().await.is_empty());
        assert!(!state.profiles.read().await.is_empty());
    }

    #[tokio::test]
    async fn mass_rebuild_rejects_packages_missing_upstream_repo_url() {
        let state = test_state(false);
        state.tags.write().await.push(TagRecord {
            id: Uuid::new_v4(),
            name: "demo-build".into(),
            distro_profile_id: "fedora-44".into(),
            parent_tags: vec![],
            locked: false,
            description: String::new(),
            is_side_tag: false,
            base_tag: None,
            merged_at: None,
            archived: false,
        });
        state.targets.write().await.push(TargetRecord {
            id: Uuid::new_v4(),
            name: "demo-target".into(),
            distro_profile_id: "fedora-44".into(),
            build_tag: "demo-build".into(),
            dest_tag: "demo-build".into(),
            enabled_arches: vec!["x86_64".into()],
        });

        let err = create_mass_rebuild(
            State(state),
            HeaderMap::new(),
            Json(CreateMassRebuildReq {
                name: "test-mass".into(),
                target_name: "demo-target".into(),
                packages: vec!["unregistered-pkg".into()],
                wave_size: 2,
                use_side_tag: false,
                nvr_suffix: "mass1".into(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn auth_provider_enforces_bearer_token_when_required() {
        let state = test_state(true);
        let empty = HeaderMap::new();
        assert!(require_principal(&state, &empty).await.is_err());

        let mut good = HeaderMap::new();
        good.insert(
            http::header::AUTHORIZATION,
            "Bearer bi_test_admin".parse().unwrap(),
        );
        let p = require_principal(&state, &good).await.unwrap();
        assert!(p.has_role(Role::Admin));
    }

    #[tokio::test]
    async fn impacted_builds_reverse_lookup_matches_installed_package_version() {
        let state = test_state(false);
        let now = Utc::now();
        let build_id = Uuid::new_v4();
        let pkg = buildit_core::InstalledPackage {
            name: "openssl-libs".into(),
            epoch: Some("1".into()),
            version: "3.2.1".into(),
            release: Some("2.fc44".into()),
            arch: Some("x86_64".into()),
            checksum: Some("sha256:abcd".into()),
            source: buildit_core::InstalledPackageSource::External,
        };
        state.env_images.write().await.push(EnvImageRecord {
            env_key: "br-key-1".into(),
            layer_kind: EnvLayerKind::Buildroot,
            parent_env_key: Some("base-key-1".into()),
            distro_profile_id: "fedora-44".into(),
            arch: "x86_64".into(),
            buildroot_mode: buildit_core::BuildrootMode::RepoScratch,
            repo_snapshot_id: Some("snap-1".into()),
            oci_ref: "127.0.0.1:5000/buildit-env/fedora-44/x86_64:br-key-1".into(),
            oci_digest: Some("sha256:deadbeef".into()),
            deps: vec!["openssl-devel".into()],
            installed_packages: vec![pkg.clone()],
            size_bytes: 1000,
            hit_count: 1,
            pinned: false,
            last_used_at: now,
            created_at: now,
        });
        state.builds.write().await.push(BuildRecord {
            id: build_id,
            target_name: "demo-release".into(),
            distro_profile_id: "fedora-44".into(),
            package_id: None,
            package_name: "sample-pkg".into(),
            nvr: "sample-pkg-0.1.0-1.fc44".into(),
            is_scratch: false,
            source_type: SourceType::Git,
            source_uri: "https://git.example.com/org/sample-pkg.git".into(),
            source_ref: "main".into(),
            source_commit: None,
            arches: vec!["x86_64".into()],
            tags: vec!["demo-candidate".into()],
            state: BuildState::Succeeded,
            env_key: Some("br-key-1".into()),
            env_cache_hit: Some(false),
            base_cache_hit: Some(false),
            error_summary: None,
            manifest: Some(BuildManifest {
                schema_version: ENV_KEY_SCHEMA_VERSION,
                distro_profile_id: "fedora-44".into(),
                arch: "x86_64".into(),
                buildroot_mode: buildit_core::BuildrootMode::RepoScratch,
                base_env_key: "base-key-1".into(),
                env_key: "br-key-1".into(),
                env_image_ref: "127.0.0.1:5000/buildit-env/fedora-44/x86_64:br-key-1".into(),
                env_image_digest: Some("sha256:deadbeef".into()),
                base_image_size_bytes: Some(500),
                env_image_size_bytes: Some(1000),
                env_cache_hit: false,
                base_cache_hit: false,
                base_repo_snapshot_id: "base-snap-1".into(),
                repo_snapshot_id: "snap-1".into(),
                internal_repos: vec![],
                source_uri: "https://git.example.com/org/sample-pkg.git".into(),
                source_ref: "main".into(),
                source_commit: None,
                source_sha256: None,
            source_date_epoch: None,
                resolved_build_deps: vec!["openssl-devel".into()],
                base_installed_packages: vec![],
                installed_packages: vec![pkg],
                network_isolated: true,
                compile_cache_mode: CompileCacheMode::Strict,
                built_at: now,
            }),
            artifacts: vec![],
            repo_index_sha256: None,
            base_dockerfile: None,
            buildroot_dockerfile: None,
            compile_cache_mode: CompileCacheMode::Strict,
            created_by: "admin".into(),
            created_at: now,
            finished_at: Some(now),
        });

        let Json(resp) = list_impacted_builds(
            State(state.clone()),
            Path("openssl-libs".into()),
            Query(ImpactedBuildsQuery {
                version: Some("3.2.1".into()),
                release: None,
                arch: Some("x86_64".into()),
                distro: Some("fedora-44".into()),
            }),
        )
        .await;
        assert_eq!(resp["count"], 1);
        assert_eq!(resp["impacted_builds"][0]["nvr"], "sample-pkg-0.1.0-1.fc44");

        let Json(wrong_distro) = list_impacted_builds(
            State(state.clone()),
            Path("openssl-libs".into()),
            Query(ImpactedBuildsQuery {
                version: Some("3.2.1".into()),
                release: None,
                arch: Some("x86_64".into()),
                distro: Some("alpine-3.24".into()),
            }),
        )
        .await;
        assert_eq!(wrong_distro["count"], 0);

        let Json(miss) = list_impacted_builds(
            State(state),
            Path("openssl-libs".into()),
            Query(ImpactedBuildsQuery {
                version: Some("9.9.9".into()),
                release: None,
                arch: None,
                distro: None,
            }),
        )
        .await;
        assert_eq!(miss["count"], 0);
    }

    #[tokio::test]
    async fn stale_worker_reports_offline_and_can_be_deleted() {
        let state = test_state(false);
        let stale_id = Uuid::new_v4();
        let fresh_id = Uuid::new_v4();
        let now = Utc::now();
        state.workers.write().await.push(WorkerRecord {
            id: stale_id,
            name: "old-docker-worker".into(),
            arch: "x86_64".into(),
            runtime_kind: "docker".into(),
            concurrency: 1,
            active_tasks: 0,
            status: "online".into(),
            last_heartbeat_at: now - chrono::Duration::minutes(10),
        });
        state.workers.write().await.push(WorkerRecord {
            id: fresh_id,
            name: "live-k8s-worker".into(),
            arch: "x86_64".into(),
            runtime_kind: "kubernetes".into(),
            concurrency: 1,
            active_tasks: 0,
            status: "online".into(),
            last_heartbeat_at: now,
        });

        let Json(workers) = list_workers(State(state.clone())).await;
        assert_eq!(workers.len(), 2);
        assert_eq!(workers[0].name, "live-k8s-worker");
        assert_eq!(workers[0].status, "online");
        assert_eq!(workers[1].name, "old-docker-worker");
        assert_eq!(workers[1].status, "offline");

        let Json(ov) = overview(State(state.clone())).await;
        assert_eq!(ov["online_workers"], 1);

        let status = delete_worker(State(state.clone()), HeaderMap::new(), Path(stale_id))
            .await
            .unwrap();
        assert_eq!(status, StatusCode::NO_CONTENT);

        let Json(after) = list_workers(State(state)).await;
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, fresh_id);
    }

    #[test]
    fn installed_package_deduplicate_collapses_duplicates_and_keeps_internal() {
        let mut pkgs = vec![
            buildit_core::InstalledPackage {
                name: "glibc".into(),
                epoch: None,
                version: "2.43".into(),
                release: Some("10.fc44".into()),
                arch: Some("x86_64".into()),
                checksum: None,
                source: buildit_core::InstalledPackageSource::External,
            },
            buildit_core::InstalledPackage {
                name: "glibc".into(),
                epoch: None,
                version: "2.43".into(),
                release: Some("10.fc44".into()),
                arch: Some("x86_64".into()),
                checksum: Some("sha256:abc".into()),
                source: buildit_core::InstalledPackageSource::Internal,
            },
        ];
        buildit_core::InstalledPackage::deduplicate(&mut pkgs);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].source, buildit_core::InstalledPackageSource::Internal);
        assert_eq!(pkgs[0].checksum.as_deref(), Some("sha256:abc"));
    }

    #[tokio::test]
    async fn unified_tasks_track_hub_and_build_tasks_with_parent_child_tree() {
        let state = AppState::bootstrap(
            PathBuf::from("../../profiles"),
            HubConfig {
                registry: "127.0.0.1:5000".into(),
                registry_insecure: false,
                data_dir: std::env::temp_dir().join(format!("buildit-task-test-{}", Uuid::new_v4())),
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

        let parent = state
            .start_hub_task(
                "promote",
                "tagBuild",
                "admin",
                "demo-1.0-1 → f44-release".into(),
                "x86_64",
                None,
                None,
                json!({ "dest_tag": "f44-release" }),
            )
            .await;
        let child = state
            .start_hub_task(
                "repo",
                "newRepo",
                "admin",
                "fedora-44/f44-release (x86_64)".into(),
                "x86_64",
                None,
                Some(parent.id),
                json!({ "tag": "f44-release" }),
            )
            .await;
        state
            .append_standalone_task_log(child.id, None, "repo", "system", "[repo] indexed".into())
            .await;
        state
            .finish_hub_task(child.id, json!({ "artifact_count": 2 }))
            .await;

        let Json(active_res) = list_tasks(
            State(state.clone()),
            Query(ListTasksQuery {
                state: Some("active".into()),
                ..Default::default()
            }),
        )
        .await;
        assert_eq!(active_res["total"], 1);
        assert_eq!(active_res["tasks"][0]["id"], parent.id.to_string());
        assert_eq!(active_res["tasks"][0]["child_count"], 1);

        let Json(detail) = get_task(State(state.clone()), Path(parent.id)).await.unwrap();
        assert_eq!(detail["children"].as_array().unwrap().len(), 1);
        assert_eq!(detail["children"][0]["id"], child.id.to_string());

        let Json(child_logs) = get_task_logs(State(state), Path(child.id)).await.unwrap();
        assert_eq!(child_logs.len(), 1);
        assert_eq!(child_logs[0].line, "[repo] indexed");
    }

    #[tokio::test]
    async fn repo_directory_listing_negotiates_html_and_text_and_returns_404() {
        let state = test_state(false);
        let data_dir = state.cfg.data_dir.clone();
        state
            .store
            .put_bytes("repo/fedora-44/f44-candidate/Packages/demo-1.0-1.x86_64.rpm", b"rpmdata")
            .await
            .unwrap();
        state
            .store
            .put_bytes("repo/fedora-44/f44-candidate/repodata/repomd.xml", b"<repomd/>")
            .await
            .unwrap();
        state
            .store
            .put_bytes("repo/fedora-44/f44-candidate-other/README.txt", b"other")
            .await
            .unwrap();
        state
            .store
            .put_bytes("repo/fedora-44/f44-candidate/a<b&\"c.txt", b"escaped")
            .await
            .unwrap();
        state.tags.write().await.push(TagRecord {
            id: Uuid::new_v4(),
            name: "f44-empty".into(),
            distro_profile_id: "fedora-44".into(),
            parent_tags: vec![],
            locked: false,
            description: "empty tag".into(),
            is_side_tag: false,
            base_tag: None,
            merged_at: None,
            archived: false,
        });

        let web_dir = std::env::temp_dir().join(format!("buildit-web-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&web_dir).unwrap();
        std::fs::write(web_dir.join("index.html"), b"<html>SPA</html>").unwrap();

        let app = build_router(state)
            .fallback_service(tower_http::services::ServeDir::new(&web_dir));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Root /repo/ plain text vs HTML.
        let r = client.get(format!("{base}/repo/")).send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert!(
            r.headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/plain")
        );
        let body = r.text().await.unwrap();
        assert!(body.contains("Index of /repo/"));
        assert!(body.contains("fedora-44/"));

        let r = client
            .get(format!("{base}/repo/fedora-44/f44-candidate/"))
            .header("accept", "text/html,application/xhtml+xml,*/*;q=0.8")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert!(
            r.headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert_eq!(r.headers().get("vary").unwrap(), "Accept");
        let html = r.text().await.unwrap();
        assert!(html.contains("/repo/fedora-44/f44-candidate/Packages/"));
        assert!(html.contains("/repo/fedora-44/f44-candidate/repodata/"));
        assert!(!html.contains("f44-candidate-other"));
        // Dangerous filename chars are HTML-escaped.
        assert!(html.contains("a&lt;b&amp;&quot;c.txt"));
        assert!(!html.contains("a<b&\"c.txt"));
        // Directories appear before files.
        assert!(html.find("Packages/").unwrap() < html.find("a&lt;b").unwrap());

        // 2. Without trailing slash still lists directory as plain text.
        let r = client
            .get(format!("{base}/repo/fedora-44/f44-candidate"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let text = r.text().await.unwrap();
        assert!(text.contains("Packages/"));
        assert!(text.contains("repodata/"));
        assert!(text.contains("7 B") || text.contains("a<b&\"c.txt"));

        // 3. Subdirectory listing and exact file serving.
        let r = client
            .get(format!("{base}/repo/fedora-44/f44-candidate/repodata/"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let text = r.text().await.unwrap();
        assert!(text.contains("repomd.xml"));
        assert!(text.contains("9 B"));

        let r = client
            .get(format!("{base}/repo/fedora-44/f44-candidate/repodata/repomd.xml"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers().get("content-type").unwrap(), "application/xml");
        assert_eq!(r.text().await.unwrap(), "<repomd/>");

        // 4. Mirrorlist route still takes precedence.
        let r = client
            .get(format!("{base}/repo/fedora-44/f44-candidate/mirrorlist"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert!(
            r.text()
                .await
                .unwrap()
                .contains("/repo/fedora-44/f44-candidate")
        );

        // 5. Configured empty tag returns 200 empty listing.
        let r = client
            .get(format!("{base}/repo/fedora-44/f44-empty/"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert!(r.text().await.unwrap().contains("(empty)"));

        // 6. Wrong paths return 404 (not SPA index.html).
        for bad in [
            "/repo/no-such-distro/",
            "/repo/fedora-44/no-such-tag/",
            "/repo/fedora-44/f44-candidate/missing/",
            "/repo/fedora-44/f44-candidate/missing.rpm",
            "/repo/fedora-44/f44-candidate/repodata/repomd.xml/",
            "/repo/fedora-44/f44-candidate/%2e%2e/secret",
            "/does-not-exist",
            "/api/v1/does-not-exist",
        ] {
            let r = client.get(format!("{base}{bad}")).send().await.unwrap();
            assert_eq!(r.status(), 404, "expected 404 for {bad}");
            let body = r.text().await.unwrap();
            assert!(!body.contains("SPA"), "unexpected SPA fallback for {bad}");
        }

        // 7. Browser Accept header still gets 404 status on bad repo path.
        let r = client
            .get(format!("{base}/repo/fedora-44/missing-tag/"))
            .header("accept", "text/html")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);
        assert!(r.text().await.unwrap().contains("404 Not Found"));

        // 8. SPA root still serves index.html.
        let r = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.text().await.unwrap(), "<html>SPA</html>");

        server.abort();
        let _ = std::fs::remove_dir_all(&data_dir);
        let _ = std::fs::remove_dir_all(&web_dir);
    }

    #[test]
    fn wants_html_respects_q_zero() {
        let mut h = HeaderMap::new();
        assert!(!wants_html(&h));
        h.insert(http::header::ACCEPT, "*/*".parse().unwrap());
        assert!(!wants_html(&h));
        h.insert(
            http::header::ACCEPT,
            "text/html,application/xhtml+xml,*/*;q=0.8".parse().unwrap(),
        );
        assert!(wants_html(&h));
        h.insert(
            http::header::ACCEPT,
            "text/html;q=0, text/plain;q=1".parse().unwrap(),
        );
        assert!(!wants_html(&h));
    }

    #[tokio::test]
    async fn upload_routes_enforce_configured_max_upload_mb_and_keep_default_limit_elsewhere() {
        async fn spawn_hub(max_upload_mb: u64) -> (AppState, String, tokio::task::JoinHandle<()>) {
            let state = test_state_with_max_upload_mb(false, max_upload_mb);
            state.targets.write().await.push(TargetRecord {
                id: Uuid::new_v4(),
                name: "demo-target".into(),
                distro_profile_id: "fedora-44".into(),
                build_tag: "demo-build".into(),
                dest_tag: "demo-build".into(),
                enabled_arches: vec!["x86_64".into()],
            });
            let app = build_router(state.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            (state, format!("http://{addr}"), server)
        }

        let client = reqwest::Client::new();

        // 1. With max_upload_mb = 4, uploads > Axum's default 2 MiB succeed on both upload routes,
        // while non-upload JSON routes still enforce the default 2 MiB body limit.
        let (state_4m, base_4m, server_4m) = spawn_hub(4).await;
        let data_dir_4m = state_4m.cfg.data_dir.clone();

        let payload_2_5m = vec![b'a'; 2_621_440]; // 2.5 MiB
        let build_form = reqwest::multipart::Form::new()
            .text("target_name", "demo-target")
            .text("package_name", "bigpkg")
            .text("nvr", "bigpkg-1.0-1.fc44")
            .text("is_scratch", "true")
            .part(
                "file",
                reqwest::multipart::Part::bytes(payload_2_5m.clone())
                    .file_name("bigpkg-1.0-1.src.rpm"),
            );
        let resp = client
            .post(format!("{base_4m}/api/v1/builds/upload"))
            .multipart(build_form)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let build_json: serde_json::Value = resp.json().await.unwrap();
        let build_id = Uuid::parse_str(build_json["id"].as_str().unwrap()).unwrap();
        let source_key = build_json["source_uri"]
            .as_str()
            .unwrap()
            .strip_prefix("store://")
            .unwrap();
        assert_eq!(
            state_4m.store.get_bytes(source_key).await.unwrap().len(),
            payload_2_5m.len()
        );

        let task_id = state_4m
            .tasks
            .read()
            .await
            .iter()
            .find(|t| t.build_id == Some(build_id))
            .expect("enqueued build should create a task")
            .id;

        let artifact_sha = hex::encode(Sha256::digest(&payload_2_5m));
        let artifact_form = reqwest::multipart::Form::new()
            .text("arch", "x86_64")
            .text("filename", "bigpkg-1.0-1.x86_64.rpm")
            .text("kind", "pkg")
            .text("sha256", artifact_sha)
            .part(
                "file",
                reqwest::multipart::Part::bytes(payload_2_5m.clone())
                    .file_name("bigpkg-1.0-1.x86_64.rpm"),
            );
        let resp = client
            .post(format!("{base_4m}/api/v1/tasks/{task_id}/artifacts"))
            .multipart(artifact_form)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
        assert_eq!(
            state_4m
                .store
                .get_bytes(&format!("build-artifacts/{build_id}/bigpkg-1.0-1.x86_64.rpm"))
                .await
                .unwrap()
                .len(),
            payload_2_5m.len()
        );

        let oversized_json = format!(
            r#"{{"name":"big-tag","distro_profile_id":"fedora-44","description":"{}"}}"#,
            "x".repeat(2_621_440)
        );
        let resp = client
            .post(format!("{base_4m}/api/v1/tags"))
            .header("content-type", "application/json")
            .body(oversized_json)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        server_4m.abort();
        let _ = std::fs::remove_dir_all(&data_dir_4m);

        // 2. With max_upload_mb = 1, payloads > 1 MiB return 413 Payload Too Large on both upload routes.
        let (state_1m, base_1m, server_1m) = spawn_hub(1).await;
        let data_dir_1m = state_1m.cfg.data_dir.clone();

        // Seed a valid build + task via a small upload first so artifact upload reaches multipart parsing.
        let small_form = reqwest::multipart::Form::new()
            .text("target_name", "demo-target")
            .text("package_name", "smallpkg")
            .text("nvr", "smallpkg-1.0-1.fc44")
            .text("is_scratch", "true")
            .part(
                "file",
                reqwest::multipart::Part::bytes(b"tiny-src".to_vec())
                    .file_name("smallpkg-1.0-1.src.rpm"),
            );
        let resp = client
            .post(format!("{base_1m}/api/v1/builds/upload"))
            .multipart(small_form)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let small_build: serde_json::Value = resp.json().await.unwrap();
        let small_build_id = Uuid::parse_str(small_build["id"].as_str().unwrap()).unwrap();
        let small_task_id = state_1m
            .tasks
            .read()
            .await
            .iter()
            .find(|t| t.build_id == Some(small_build_id))
            .unwrap()
            .id;

        let payload_1_2m = vec![b'b'; 1_258_291]; // ~1.2 MiB > 1 MiB
        let too_big_build = reqwest::multipart::Form::new()
            .text("target_name", "demo-target")
            .text("package_name", "toobig")
            .text("nvr", "toobig-1.0-1.fc44")
            .text("is_scratch", "true")
            .part(
                "file",
                reqwest::multipart::Part::bytes(payload_1_2m.clone())
                    .file_name("toobig-1.0-1.src.rpm"),
            );
        let resp = client
            .post(format!("{base_1m}/api/v1/builds/upload"))
            .multipart(too_big_build)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let too_big_artifact = reqwest::multipart::Form::new()
            .text("arch", "x86_64")
            .text("filename", "toobig-1.0-1.x86_64.rpm")
            .text("kind", "pkg")
            .part(
                "file",
                reqwest::multipart::Part::bytes(payload_1_2m)
                    .file_name("toobig-1.0-1.x86_64.rpm"),
            );
        let resp = client
            .post(format!("{base_1m}/api/v1/tasks/{small_task_id}/artifacts"))
            .multipart(too_big_artifact)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        server_1m.abort();
        let _ = std::fs::remove_dir_all(&data_dir_1m);
    }

    #[tokio::test]
    async fn webhook_crud_auth_filtering_and_nvr_lifecycle() {
        use hmac::{Hmac, Mac};
        type HmacSha256 = Hmac<Sha256>;

        let state = test_state(true);
        state.tags.write().await.push(TagRecord {
            id: Uuid::new_v4(),
            name: "f44-build".into(),
            distro_profile_id: "fedora-44".into(),
            parent_tags: vec![],
            locked: false,
            description: String::new(),
            is_side_tag: false,
            base_tag: None,
            merged_at: None,
            archived: false,
        });
        state.targets.write().await.push(TargetRecord {
            id: Uuid::new_v4(),
            name: "f44-release".into(),
            distro_profile_id: "fedora-44".into(),
            build_tag: "f44-build".into(),
            dest_tag: "f44-build".into(),
            enabled_arches: vec!["x86_64".into()],
        });

        let app = build_router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Management endpoints require authentication when auth_required = true.
        assert_eq!(
            client
                .get(format!("{base}/api/v1/webhooks"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            client
                .post(format!("{base}/api/v1/webhooks"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        let auth_hdr = "Bearer bi_test_admin";

        // 2. Create webhook with explicit package_name and status_token; secrets stay hidden.
        let secret = "super-webhook-secret";
        let create_resp = client
            .post(format!("{base}/api/v1/webhooks"))
            .header("Authorization", auth_hdr)
            .json(&json!({
                "name": "demo-gh",
                "provider": "github",
                "repo_url": "https://github.com/org/demo-repo.git",
                "package_name": "demo-pkg",
                "branch_pattern": "main,release/*",
                "target_name": "f44-release",
                "secret": secret,
                "status_token": "ghp_secret_tok",
                "scratch_on_pr": true,
                "scratch_on_push": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(create_resp.status(), 201);
        let created: serde_json::Value = create_resp.json().await.unwrap();
        assert_eq!(created["has_status_token"], true);
        assert_eq!(created["package_name"], "demo-pkg");
        assert!(created.get("secret").is_none());
        assert!(created.get("status_token").is_none());
        let id = created["id"].as_str().unwrap().to_string();

        let sign = |payload: &[u8]| -> String {
            let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
            mac.update(payload);
            format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
        };

        // 3. Invalid signature is rejected with 401.
        let r = client
            .post(format!("{base}/api/v1/webhooks/github/{id}"))
            .header("x-github-event", "push")
            .header("x-hub-signature-256", "sha256=deadbeef")
            .body(r#"{"ref":"refs/heads/main","after":"11111112222222"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);

        // 4. Ping event is ignored with 200.
        let ping_body = br#"{"zen":"keep calm"}"#;
        let r: serde_json::Value = client
            .post(format!("{base}/api/v1/webhooks/github/{id}"))
            .header("x-github-event", "ping")
            .header("x-hub-signature-256", sign(ping_body))
            .body(ping_body.to_vec())
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(r["ignored"], true);

        // 5. Non-matching branch is ignored.
        let feat_body = br#"{"ref":"refs/heads/feature/x","after":"abcdef1234567890"}"#;
        let r: serde_json::Value = client
            .post(format!("{base}/api/v1/webhooks/github/{id}"))
            .header("x-github-event", "push")
            .header("x-hub-signature-256", sign(feat_body))
            .body(feat_body.to_vec())
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(r["ignored"], true);

        // 6. Matching push triggers formal build with SHA-based NVR and source_commit.
        let push_body = br#"{"ref":"refs/heads/main","after":"6c312cf987654321"}"#;
        let r: serde_json::Value = client
            .post(format!("{base}/api/v1/webhooks/github/{id}"))
            .header("x-github-event", "push")
            .header("x-hub-signature-256", sign(push_body))
            .body(push_body.to_vec())
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(r["nvr"], "demo-pkg-0.0.0-0.6c312cf");
        assert_eq!(r["is_scratch"], false);
        assert_eq!(r["source_commit"], "6c312cf987654321");

        // 7. PR opened against matching branch triggers scratch PR build.
        let pr_body = br#"{"action":"opened","number":9,"pull_request":{"head":{"ref":"release/44","sha":"fedcba9876543210"}}}"#;
        let r: serde_json::Value = client
            .post(format!("{base}/api/v1/webhooks/github/{id}"))
            .header("x-github-event", "pull_request")
            .header("x-hub-signature-256", sign(pr_body))
            .body(pr_body.to_vec())
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(r["nvr"], "demo-pkg-0.0.0-0.fedcba9.scratch.pr-9");
        assert_eq!(r["is_scratch"], true);

        // 8. PATCH disables rule and clears status token.
        let patched: serde_json::Value = client
            .patch(format!("{base}/api/v1/webhooks/{id}"))
            .header("Authorization", auth_hdr)
            .json(&json!({ "enabled": false, "clear_status_token": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["enabled"], false);
        assert_eq!(patched["has_status_token"], false);

        // Disabled webhook returns 404.
        let r = client
            .post(format!("{base}/api/v1/webhooks/github/{id}"))
            .header("x-github-event", "push")
            .header("x-hub-signature-256", sign(push_body))
            .body(push_body.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);

        // 9. DELETE removes webhook.
        let r = client
            .delete(format!("{base}/api/v1/webhooks/{id}"))
            .header("Authorization", auth_hdr)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 204);

        let list: Vec<serde_json::Value> = client
            .get(format!("{base}/api/v1/webhooks"))
            .header("Authorization", auth_hdr)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(list.is_empty());

        server.abort();
    }

    #[tokio::test]
    async fn webhook_crud_allows_anonymous_when_auth_not_required() {
        let state = test_state(false);
        state.targets.write().await.push(TargetRecord {
            id: Uuid::new_v4(),
            name: "f44-release".into(),
            distro_profile_id: "fedora-44".into(),
            build_tag: "f44-build".into(),
            dest_tag: "f44-build".into(),
            enabled_arches: vec!["x86_64".into()],
        });
        let p = require_webhook_writer(&state, &HeaderMap::new()).await.unwrap();
        assert_eq!(p.provider, "anonymous");
    }

    #[tokio::test]
    async fn web_session_login_logout_and_token_revocation_cascade() {
        let state = test_state(true);
        let data_dir = state.cfg.data_dir.clone();
        let app = build_router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Unauthenticated /api/v1/auth/status reports auth_required=true and principal=null.
        let status_json: serde_json::Value = client
            .get(format!("{base}/api/v1/auth/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status_json["auth_required"], true);
        assert!(status_json["principal"].is_null());
        assert_eq!(status_json["methods"], json!(["token"]));

        // Unauthenticated GET /api/v1/auth/tokens is rejected with 401.
        assert_eq!(
            client
                .get(format!("{base}/api/v1/auth/tokens"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        // 2. Bad token login fails with 401.
        assert_eq!(
            client
                .post(format!("{base}/api/v1/auth/login"))
                .json(&json!({ "token": "bi_wrong_token" }))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        // 3. Valid admin login mints HttpOnly SameSite=Lax cookie (+ Secure when X-Forwarded-Proto=https).
        let login_resp = client
            .post(format!("{base}/api/v1/auth/login"))
            .header("x-forwarded-proto", "https")
            .json(&json!({ "token": "bi_test_admin" }))
            .send()
            .await
            .unwrap();
        assert_eq!(login_resp.status(), 200);
        let set_cookie = login_resp
            .headers()
            .get(http::header::SET_COOKIE)
            .expect("login must set session cookie")
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
        assert!(set_cookie.contains("SameSite=Lax"), "{set_cookie}");
        assert!(set_cookie.contains("Secure"), "{set_cookie}");
        let admin_cookie = set_cookie.split(';').next().unwrap().to_string();
        assert!(admin_cookie.starts_with("buildit_session=bs_"));
        let login_body: serde_json::Value = login_resp.json().await.unwrap();
        assert_eq!(login_body["principal"]["provider"], "session");
        assert_eq!(login_body["principal"]["subject"], "admin");

        // 4. Session cookie authenticates /api/v1/auth/status, /api/v1/webhooks, and /api/v1/auth/tokens.
        let authed_status: serde_json::Value = client
            .get(format!("{base}/api/v1/auth/status"))
            .header("Cookie", &admin_cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(authed_status["principal"]["provider"], "session");
        assert_eq!(authed_status["principal"]["subject"], "admin");

        assert_eq!(
            client
                .get(format!("{base}/api/v1/webhooks"))
                .header("Cookie", &admin_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            200
        );

        let tokens_list: Vec<serde_json::Value> = client
            .get(format!("{base}/api/v1/auth/tokens"))
            .header("Cookie", &admin_cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(tokens_list.len(), 1);
        assert_eq!(tokens_list[0]["is_bootstrap"], true);
        assert!(tokens_list[0].get("token_hash").is_none());
        let bootstrap_id = tokens_list[0]["id"].as_str().unwrap().to_string();

        // Bootstrap admin token cannot be revoked via API.
        assert_eq!(
            client
                .delete(format!("{base}/api/v1/auth/tokens/{bootstrap_id}"))
                .header("Cookie", &admin_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );

        // 5. Issue a maintainer token, log into a second web session with it, verify non-admin gets 403 on /auth/tokens.
        let created_tok: serde_json::Value = client
            .post(format!("{base}/api/v1/auth/tokens"))
            .header("Cookie", &admin_cookie)
            .json(&json!({ "name": "ci-maint", "roles": ["maintainer"] }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let maint_tok_id = created_tok["id"].as_str().unwrap().to_string();
        let maint_raw = created_tok["token"].as_str().unwrap().to_string();

        let maint_login = client
            .post(format!("{base}/api/v1/auth/login"))
            .json(&json!({ "token": maint_raw }))
            .send()
            .await
            .unwrap();
        assert_eq!(maint_login.status(), 200);
        let maint_cookie = maint_login
            .headers()
            .get(http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        assert_eq!(
            client
                .get(format!("{base}/api/v1/webhooks"))
                .header("Cookie", &maint_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(
            client
                .get(format!("{base}/api/v1/auth/tokens"))
                .header("Cookie", &maint_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            403
        );

        // 6. Revoking the maintainer API token immediately cascades to its web session!
        assert_eq!(
            client
                .delete(format!("{base}/api/v1/auth/tokens/{maint_tok_id}"))
                .header("Cookie", &admin_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        assert_eq!(
            client
                .get(format!("{base}/api/v1/webhooks"))
                .header("Cookie", &maint_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        // 7. Logout clears cookie and invalidates admin session.
        let logout_resp = client
            .post(format!("{base}/api/v1/auth/logout"))
            .header("Cookie", &admin_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(logout_resp.status(), 200);
        let cleared = logout_resp
            .headers()
            .get(http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cleared.contains("Max-Age=0"), "{cleared}");

        assert_eq!(
            client
                .get(format!("{base}/api/v1/webhooks"))
                .header("Cookie", &admin_cookie)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        server.abort();
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn stateless_repo_hydration_and_ordered_sync_preserve_existing_packages() {
        use std::sync::{Arc, Mutex};
        use async_trait::async_trait;
        use buildit_storage::{ArtifactStore, StorageError, StoredObjectMeta};

        #[derive(Default)]
        struct MemoryRemoteStore {
            objects: Mutex<BTreeMap<String, Vec<u8>>>,
            put_order: Mutex<Vec<String>>,
        }

        #[async_trait]
        impl ArtifactStore for MemoryRemoteStore {
            async fn put_bytes(
                &self,
                key: &str,
                bytes: &[u8],
            ) -> Result<StoredObjectMeta, StorageError> {
                self.objects
                    .lock()
                    .unwrap()
                    .insert(key.to_string(), bytes.to_vec());
                self.put_order.lock().unwrap().push(key.to_string());
                Ok(StoredObjectMeta {
                    key: key.to_string(),
                    size_bytes: bytes.len() as u64,
                    sha256: hex::encode(Sha256::digest(bytes)),
                })
            }

            async fn get_bytes(&self, key: &str) -> Result<Vec<u8>, StorageError> {
                self.objects
                    .lock()
                    .unwrap()
                    .get(key)
                    .cloned()
                    .ok_or_else(|| StorageError::Backend(format!("missing {key}")))
            }

            async fn exists(&self, key: &str) -> Result<bool, StorageError> {
                Ok(self.objects.lock().unwrap().contains_key(key))
            }

            async fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
                let mut keys: Vec<String> = self
                    .objects
                    .lock()
                    .unwrap()
                    .keys()
                    .filter(|k| k.starts_with(prefix))
                    .cloned()
                    .collect();
                keys.sort();
                Ok(keys)
            }

            fn resolve_local_path(&self, _key: &str) -> Option<PathBuf> {
                None
            }
        }

        let mut state = test_state(false);
        let data_dir = state.cfg.data_dir.clone();
        let mem = Arc::new(MemoryRemoteStore::default());
        mem.put_bytes(
            "repo/demo/demo-release/noarch/existing-1.0-1.noarch.rpm",
            b"existing-rpm-bytes",
        )
        .await
        .unwrap();
        mem.put_bytes(
            "repo/demo/demo-release/SRPMS/existing-1.0-1.src.rpm",
            b"existing-srpm-bytes",
        )
        .await
        .unwrap();
        mem.put_bytes(
            "repo/demo/demo-release/repodata/repomd.xml",
            b"<stale-repomd/>",
        )
        .await
        .unwrap();
        mem.put_order.lock().unwrap().clear();
        state.store = mem.clone();

        let repo_root = data_dir.join("repo/demo/demo-release");
        let prefix = "repo/demo/demo-release";

        // 1. Cold stateless Hub hydrates existing RPMs but skips stale repodata/.
        let existing_keys = hydrate_repo_dir_from_store(&state, &repo_root, prefix)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(repo_root.join("noarch/existing-1.0-1.noarch.rpm")).unwrap(),
            b"existing-rpm-bytes"
        );
        assert_eq!(
            std::fs::read(repo_root.join("SRPMS/existing-1.0-1.src.rpm")).unwrap(),
            b"existing-srpm-bytes"
        );
        assert!(!repo_root.join("repodata/repomd.xml").exists());
        assert!(existing_keys.contains("repo/demo/demo-release/noarch/existing-1.0-1.noarch.rpm"));

        // 2. Simulate adding a new signed RPM and regenerating repodata/.
        std::fs::write(
            repo_root.join("noarch/newpkg-1.0-1.noarch.rpm"),
            b"new-rpm-bytes",
        )
        .unwrap();
        std::fs::create_dir_all(repo_root.join("repodata")).unwrap();
        std::fs::write(
            repo_root.join("repodata/aaa-primary.xml.zst"),
            b"primary-blob",
        )
        .unwrap();
        std::fs::write(repo_root.join("repodata/repomd.xml"), b"<fresh-repomd/>").unwrap();

        sync_repo_dir_to_store(
            &state,
            &repo_root,
            prefix,
            &existing_keys,
            &["newpkg-1.0-1.noarch.rpm".to_string()],
        )
        .await
        .unwrap();

        let uploaded = mem.put_order.lock().unwrap().clone();
        assert!(
            !uploaded.contains(&"repo/demo/demo-release/noarch/existing-1.0-1.noarch.rpm".to_string()),
            "untouched existing RPM should not be re-uploaded: {uploaded:?}"
        );
        assert!(uploaded.contains(&"repo/demo/demo-release/noarch/newpkg-1.0-1.noarch.rpm".to_string()));
        assert!(uploaded.contains(&"repo/demo/demo-release/repodata/aaa-primary.xml.zst".to_string()));
        assert_eq!(
            uploaded.last().map(String::as_str),
            Some("repo/demo/demo-release/repodata/repomd.xml"),
            "repomd.xml must be uploaded last so clients never see a dangling index: {uploaded:?}"
        );

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn tag_repo_and_repos_endpoints_list_published_packages_and_links() {
        let state = test_state(false);
        let data_dir = state.cfg.data_dir.clone();

        state.tags.write().await.extend([
            TagRecord {
                id: Uuid::new_v4(),
                name: "f44-candidate".into(),
                distro_profile_id: "fedora-44".into(),
                parent_tags: vec![],
                locked: false,
                description: "Fedora candidate".into(),
                is_side_tag: false,
                base_tag: None,
                merged_at: None,
                archived: false,
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "alpine-candidate".into(),
                distro_profile_id: "alpine-3.24".into(),
                parent_tags: vec![],
                locked: false,
                description: "Alpine candidate".into(),
                is_side_tag: false,
                base_tag: None,
                merged_at: None,
                archived: false,
            },
            TagRecord {
                id: Uuid::new_v4(),
                name: "f44-side-old".into(),
                distro_profile_id: "fedora-44".into(),
                parent_tags: vec!["f44-candidate".into()],
                locked: false,
                description: "Archived side tag".into(),
                is_side_tag: true,
                base_tag: Some("f44-candidate".into()),
                merged_at: Some(Utc::now()),
                archived: true,
            },
        ]);

        let rpm_build_id = Uuid::new_v4();
        let apk_build_id = Uuid::new_v4();
        let now = Utc::now();
        state.builds.write().await.extend([
            BuildRecord {
                id: rpm_build_id,
                package_id: None,
                target_name: "f44-release".into(),
                distro_profile_id: "fedora-44".into(),
                package_name: "demo".into(),
                nvr: "demo-1.0-1.fc44".into(),
                is_scratch: false,
                source_type: SourceType::Git,
                source_uri: "https://example.com/demo.git".into(),
                source_ref: "main".into(),
                source_commit: None,
                arches: vec!["x86_64".into()],
                tags: vec!["f44-candidate".into()],
                state: BuildState::Succeeded,
                env_key: None,
                env_cache_hit: None,
                base_cache_hit: None,
                error_summary: None,
                manifest: None,
                artifacts: vec![
                    BuildArtifactDto {
                        filename: "demo-1.0-1.fc44.x86_64.rpm".into(),
                        arch: "x86_64".into(),
                        kind: "pkg".into(),
                        size_bytes: 12,
                        sha256: "aaaa1111bbbb2222".into(),
                        unsigned_sha256: None,
                        signed: true,
                        download_url: format!(
                            "/artifacts/{rpm_build_id}/demo-1.0-1.fc44.x86_64.rpm"
                        ),
                    },
                    BuildArtifactDto {
                        filename: "demo-1.0-1.fc44.src.rpm".into(),
                        arch: "src".into(),
                        kind: "src".into(),
                        size_bytes: 8,
                        sha256: "cccc3333dddd4444".into(),
                        unsigned_sha256: None,
                        signed: true,
                        download_url: format!("/artifacts/{rpm_build_id}/demo-1.0-1.fc44.src.rpm"),
                    },
                ],
                repo_index_sha256: Some("idx1".into()),
                base_dockerfile: None,
                buildroot_dockerfile: None,
                compile_cache_mode: CompileCacheMode::Strict,
                created_by: "admin".into(),
                created_at: now,
                finished_at: Some(now),
            },
            BuildRecord {
                id: apk_build_id,
                package_id: None,
                target_name: "alpine-release".into(),
                distro_profile_id: "alpine-3.24".into(),
                package_name: "hello".into(),
                nvr: "hello-2.0-r0".into(),
                is_scratch: false,
                source_type: SourceType::Git,
                source_uri: "https://example.com/hello.git".into(),
                source_ref: "main".into(),
                source_commit: None,
                arches: vec!["aarch64".into()],
                tags: vec!["alpine-candidate".into()],
                state: BuildState::Succeeded,
                env_key: None,
                env_cache_hit: None,
                base_cache_hit: None,
                error_summary: None,
                manifest: None,
                artifacts: vec![BuildArtifactDto {
                    filename: "hello-2.0-r0.apk".into(),
                    arch: "aarch64".into(),
                    kind: "pkg".into(),
                    size_bytes: 10,
                    sha256: "eeee5555ffff6666".into(),
                    unsigned_sha256: None,
                    signed: true,
                    download_url: format!("/artifacts/{apk_build_id}/hello-2.0-r0.apk"),
                }],
                repo_index_sha256: Some("idx2".into()),
                base_dockerfile: None,
                buildroot_dockerfile: None,
                compile_cache_mode: CompileCacheMode::Strict,
                created_by: "admin".into(),
                created_at: now,
                finished_at: Some(now),
            },
        ]);

        state
            .store
            .put_bytes(
                "repo/fedora-44/f44-candidate/Packages/demo-1.0-1.fc44.x86_64.rpm",
                b"rpm-bin-data",
            )
            .await
            .unwrap();
        state
            .store
            .put_bytes(
                "repo/fedora-44/f44-candidate/SRPMS/demo-1.0-1.fc44.src.rpm",
                b"src-data",
            )
            .await
            .unwrap();
        state
            .store
            .put_bytes(
                "repo/fedora-44/f44-candidate/repodata/repomd.xml",
                b"<repomd/>",
            )
            .await
            .unwrap();
        state
            .store
            .put_bytes(
                "repo/alpine-3.24/alpine-candidate/aarch64/hello-2.0-r0.apk",
                b"apk-binary",
            )
            .await
            .unwrap();
        state
            .store
            .put_bytes(
                "repo/alpine-3.24/alpine-candidate/noarch/hello-2.0-r0.apk",
                b"apk-binary",
            )
            .await
            .unwrap();
        state
            .store
            .put_bytes(
                "repo/alpine-3.24/alpine-candidate/aarch64/APKINDEX.tar.gz",
                b"idx",
            )
            .await
            .unwrap();

        let app = build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Single tag repo listing enriches artifacts from tagged builds and separates metadata.
        let r = client
            .get(format!("{base}/api/v1/tags/f44-candidate/repo"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let rpm_repo: serde_json::Value = r.json().await.unwrap();
        assert_eq!(rpm_repo["tag"], "f44-candidate");
        assert_eq!(rpm_repo["distro_profile_id"], "fedora-44");
        assert_eq!(rpm_repo["repo_url"], "/repo/fedora-44/f44-candidate/");
        assert_eq!(
            rpm_repo["mirrorlist_url"],
            "/repo/fedora-44/f44-candidate/mirrorlist"
        );
        assert_eq!(rpm_repo["package_count"], 2);
        assert_eq!(rpm_repo["metadata_count"], 1);
        assert_eq!(rpm_repo["total_size_bytes"], 20);
        let pkgs = rpm_repo["packages"].as_array().unwrap();
        assert_eq!(pkgs[0]["filename"], "demo-1.0-1.fc44.src.rpm");
        assert_eq!(pkgs[0]["arch"], "src");
        assert_eq!(pkgs[0]["kind"], "src");
        assert_eq!(
            pkgs[0]["download_url"],
            "/repo/fedora-44/f44-candidate/SRPMS/demo-1.0-1.fc44.src.rpm"
        );
        assert_eq!(pkgs[1]["filename"], "demo-1.0-1.fc44.x86_64.rpm");
        assert_eq!(pkgs[1]["arch"], "x86_64");
        assert_eq!(pkgs[1]["signed"], true);
        assert_eq!(pkgs[1]["nvr"], "demo-1.0-1.fc44");
        assert_eq!(pkgs[1]["build_id"], rpm_build_id.to_string());
        assert_eq!(
            pkgs[1]["artifact_download_url"],
            format!("/artifacts/{rpm_build_id}/demo-1.0-1.fc44.x86_64.rpm")
        );
        assert_eq!(
            rpm_repo["metadata_files"][0]["download_url"],
            "/repo/fedora-44/f44-candidate/repodata/repomd.xml"
        );

        // 2. Filtering by arch and search works.
        let r = client
            .get(format!(
                "{base}/api/v1/tags/f44-candidate/repo?arch=x86_64&search=demo"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let filtered: serde_json::Value = r.json().await.unwrap();
        assert_eq!(filtered["package_count"], 1);
        assert_eq!(filtered["packages"][0]["arch"], "x86_64");

        // 3. APK tag repo preserves directory arches (aarch64 and noarch) while linking build metadata.
        let r = client
            .get(format!("{base}/api/v1/tags/alpine-candidate/repo"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let apk_repo: serde_json::Value = r.json().await.unwrap();
        assert_eq!(apk_repo["package_count"], 2);
        assert_eq!(apk_repo["metadata_count"], 1);
        let apk_arches: Vec<&str> = apk_repo["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["arch"].as_str().unwrap())
            .collect();
        assert_eq!(apk_arches, vec!["aarch64", "noarch"]);
        assert_eq!(apk_repo["packages"][0]["nvr"], "hello-2.0-r0");
        assert_eq!(apk_repo["packages"][1]["nvr"], "hello-2.0-r0");

        // 4. Unknown tag returns 404.
        let r = client
            .get(format!("{base}/api/v1/tags/no-such-tag/repo"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);

        // 5. GET /api/v1/repos lists all active tag repos (excluding archived by default).
        let r = client
            .get(format!("{base}/api/v1/repos"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let all_repos: serde_json::Value = r.json().await.unwrap();
        assert_eq!(all_repos["count"], 2);
        let repo_tags: Vec<&str> = all_repos["repos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["tag"].as_str().unwrap())
            .collect();
        assert_eq!(repo_tags, vec!["alpine-candidate", "f44-candidate"]);

        // 6. include_archived=true returns archived side-tags too; distro filter narrows results.
        let r = client
            .get(format!(
                "{base}/api/v1/repos?distro=fedora-44&include_archived=true"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let f44_repos: serde_json::Value = r.json().await.unwrap();
        assert_eq!(f44_repos["count"], 2);

        // 7. GET /api/v1/builds supports ?tag= and ?package= filters.
        let r = client
            .get(format!(
                "{base}/api/v1/builds?tag=alpine-candidate&package=hello"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let filtered_builds: Vec<serde_json::Value> = r.json().await.unwrap();
        assert_eq!(filtered_builds.len(), 1);
        assert_eq!(filtered_builds[0]["nvr"], "hello-2.0-r0");

        server.abort();
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
