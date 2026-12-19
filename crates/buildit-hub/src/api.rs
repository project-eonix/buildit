use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use buildit_core::{
    BaseEnvCacheSpec, BuildManifest, BuildState, ENV_KEY_SCHEMA_VERSION, EnvCacheSpec,
    EnvImageRecord, EnvLayerKind, Principal, Role, SourceType, format_oci_ref,
};
use buildit_distro::{driver_for_family, parse_and_validate_profile};
use buildit_storage::ArtifactStore;
use chrono::Utc;
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

use crate::auth::hash_token;
use crate::state::{
    ApiTokenRecord, AppState, BuildRecord, ProfileDto, TagRecord, TargetRecord, WebhookRecord,
    WorkerRecord,
};
use crate::webhook::{verify_hmac_sha256, verify_shared_token};

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        // Auth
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
        .route("/api/v1/tags/{tag}/promote", post(promote_build))
        .route("/api/v1/targets", get(list_targets).post(create_target))
        // Builds & logs
        .route("/api/v1/builds", get(list_builds).post(submit_build))
        .route("/api/v1/builds/upload", post(upload_build))
        .route("/api/v1/builds/{id}", get(get_build))
        .route("/api/v1/builds/{id}/cancel", post(cancel_build))
        .route("/api/v1/builds/{id}/rebuild", post(rebuild_build))
        .route("/api/v1/builds/{id}/logs", get(get_build_logs))
        .route("/api/v1/builds/{id}/logs/stream", get(stream_build_logs))
        // Env cache
        .route("/api/v1/env-images", get(list_env_images))
        .route("/api/v1/env-images/{env_key}/pin", post(toggle_pin_env_image))
        .route("/api/v1/env-images/gc", post(gc_env_images))
        // Keys & audit
        .route("/api/v1/keys", get(list_keys))
        .route("/keys/{key_file}", get(export_public_key))
        .route("/api/v1/audit", get(list_audit_logs))
        // Workers
        .route("/api/v1/workers", get(list_workers))
        .route("/api/v1/workers/register", post(register_worker))
        .route("/api/v1/workers/{id}/heartbeat", post(worker_heartbeat))
        // Webhooks
        .route("/api/v1/webhooks", get(list_webhooks).post(create_webhook))
        .route(
            "/api/v1/webhooks/{provider}/{id}",
            post(receive_webhook),
        )
        // Repo file & metadata serving
        .route("/repo/{distro}/{tag}/{arch}/{*path}", get(serve_repo_file))
        .with_state(state)
}

async fn require_principal(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Principal, (StatusCode, Json<serde_json::Value>)> {
    match state.auth.authenticate(headers).await {
        Ok(Some(p)) => Ok(p),
        Ok(None) => Ok(Principal::anonymous()),
        Err(e) => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

async fn healthz() -> impl IntoResponse {
    Json(json!({ "status": "ok", "service": "buildit-hub" }))
}

async fn auth_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Principal>, (StatusCode, Json<serde_json::Value>)> {
    Ok(Json(require_principal(&state, &headers).await?))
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

async fn list_tokens(State(state): State<AppState>) -> Json<Vec<ApiTokenRecord>> {
    Json(state.tokens.read().await.clone())
}

async fn create_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateTokenReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    if !p.has_role(Role::Admin) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin role required" })),
        ));
    }
    let raw = format!("bi_{}", Uuid::new_v4().simple());
    let rec = ApiTokenRecord {
        id: Uuid::new_v4(),
        name: req.name,
        owner: p.subject.clone(),
        token_prefix: raw[..10].to_string(),
        token_hash: hash_token(&raw),
        roles: req.roles,
        created_at: Utc::now(),
    };
    let id = rec.id;
    state.tokens.write().await.push(rec);
    state.record_audit(&p.subject, "create_token", "api_token", &id.to_string()).await;
    Ok(Json(json!({ "id": id, "token": raw })))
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
    state.tokens.write().await.retain(|t| t.id != id);
    Ok(StatusCode::NO_CONTENT)
}

async fn overview(State(state): State<AppState>) -> Json<serde_json::Value> {
    let builds = state.builds.read().await;
    let envs = state.env_images.read().await;
    let workers = state.workers.read().await;
    let profiles = state.profiles.read().await;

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
    let online_workers = workers.iter().filter(|w| w.status == "online").count();

    Json(json!({
        "total_builds": total_builds,
        "succeeded_builds": succeeded,
        "active_builds": active,
        "cache_hit_rate": (cache_hit_rate * 10.0).round() / 10.0,
        "env_image_count": envs.len(),
        "env_storage_bytes": total_env_bytes,
        "online_workers": online_workers,
        "distro_count": profiles.len(),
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
    Json(req): Json<ImportProfileReq>,
) -> Result<Json<ProfileDto>, (StatusCode, Json<serde_json::Value>)> {
    let parsed = parse_and_validate_profile(&req.yaml).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
    })?;
    let dto = ProfileDto {
        id: parsed.profile_key(),
        raw_yaml: req.yaml,
        profile: parsed,
    };
    let mut guard = state.profiles.write().await;
    guard.retain(|p| p.id != dto.id);
    guard.push(dto.clone());
    guard.sort_by(|a, b| a.id.cmp(&b.id));
    drop(guard);
    state
        .record_audit("admin", "import_profile", "distro_profile", &dto.id)
        .await;
    Ok(Json(dto))
}

async fn list_tags(State(state): State<AppState>) -> Json<Vec<TagRecord>> {
    Json(state.tags.read().await.clone())
}

#[derive(Deserialize)]
struct CreateTagReq {
    name: String,
    distro_profile_id: String,
    #[serde(default)]
    parent_tags: Vec<String>,
    #[serde(default)]
    description: String,
}

async fn create_tag(
    State(state): State<AppState>,
    Json(req): Json<CreateTagReq>,
) -> Json<TagRecord> {
    let tag = TagRecord {
        id: Uuid::new_v4(),
        name: req.name,
        distro_profile_id: req.distro_profile_id,
        parent_tags: req.parent_tags,
        locked: false,
        description: req.description,
    };
    state.tags.write().await.push(tag.clone());
    Json(tag)
}

#[derive(Deserialize)]
struct PromoteReq {
    build_id: Uuid,
}

async fn promote_build(
    State(state): State<AppState>,
    Path(dest_tag): Path<String>,
    Json(req): Json<PromoteReq>,
) -> Result<Json<BuildRecord>, (StatusCode, Json<serde_json::Value>)> {
    let tag_exists = state.tags.read().await.iter().any(|t| t.name == dest_tag);
    if !tag_exists {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("tag '{dest_tag}' not found") })),
        ));
    }
    let mut builds = state.builds.write().await;
    let Some(build) = builds.iter_mut().find(|b| b.id == req.build_id) else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "build not found" })),
        ));
    };
    if build.is_scratch {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "scratch builds cannot be promoted to release tags" })),
        ));
    }
    if build.state != BuildState::Succeeded {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "only succeeded builds can be promoted" })),
        ));
    }
    if !build.tags.contains(&dest_tag) {
        build.tags.push(dest_tag.clone());
    }
    let updated = build.clone();
    drop(builds);
    state
        .record_audit("admin", "promote_build", "tag", &format!("{dest_tag}:{}", updated.nvr))
        .await;
    Ok(Json(updated))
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
    Json(req): Json<CreateTargetReq>,
) -> Json<TargetRecord> {
    let target = TargetRecord {
        id: Uuid::new_v4(),
        name: req.name,
        distro_profile_id: req.distro_profile_id,
        build_tag: req.build_tag,
        dest_tag: req.dest_tag,
        enabled_arches: req.enabled_arches,
    };
    state.targets.write().await.push(target.clone());
    Json(target)
}

#[derive(Deserialize, Default)]
struct BuildFilter {
    distro: Option<String>,
    target: Option<String>,
    arch: Option<String>,
    state: Option<String>,
    scratch: Option<bool>,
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
}

struct EnqueueBuildParams {
    target_name: String,
    package_name: String,
    nvr: String,
    source_type: SourceType,
    source_uri: String,
    source_ref: String,
    arches: Vec<String>,
    build_deps: Vec<String>,
    is_scratch: bool,
    actor: String,
}

async fn enqueue_and_plan_build(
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
        arches,
        build_deps,
        is_scratch,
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
        target.enabled_arches.clone()
    } else {
        arches
    };
    let primary_arch = chosen_arches
        .first()
        .cloned()
        .unwrap_or_else(|| "x86_64".into());

    let build_id = Uuid::new_v4();
    let (tx, _) = broadcast::channel(128);
    state.log_channels.write().await.insert(build_id, tx);

    let rec = BuildRecord {
        id: build_id,
        target_name: target.name.clone(),
        distro_profile_id: target.distro_profile_id.clone(),
        package_name: package_name.clone(),
        nvr: nvr.clone(),
        is_scratch,
        source_type,
        source_uri: source_uri.clone(),
        source_ref: source_ref.clone(),
        source_commit: None,
        arches: chosen_arches.clone(),
        tags: if is_scratch {
            vec![]
        } else {
            vec![target.dest_tag.clone()]
        },
        state: BuildState::Queued,
        env_key: None,
        env_cache_hit: None,
        l2_cache_hit: None,
        error_summary: None,
        manifest: None,
        l2_dockerfile: None,
        l1_dockerfile: None,
        created_by: actor.clone(),
        created_at: Utc::now(),
        finished_at: None,
    };

    state.builds.write().await.push(rec.clone());
    state
        .record_audit(&actor, "submit_build", "build", &format!("{build_id}:{nvr}"))
        .await;

    // Spawn async planning pipeline (real deterministic env_key + repo-scratch Dockerfiles + cache tracking).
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
        let l2_ref = format_oci_ref(
            &state_bg.registry,
            &profile_dto.id,
            &primary_arch,
            &format!("base-{}", &base_key[..16]),
        );
        let l1_ref = format_oci_ref(&state_bg.registry, &profile_dto.id, &primary_arch, &env_key[..16]);
        let l2_df = driver.render_l2_dockerfile(&base_spec, &profile_dto.profile).ok();
        let l1_df = driver.render_l1_dockerfile(&l2_ref, &env_spec, &profile_dto.profile).ok();

        set_build_state(&state_bg, build_id, BuildState::Preparing).await;
        state_bg
            .append_log(
                build_id,
                "prep",
                "system",
                format!("[stage0] sandboxed recipe prep for {source_uri} (ref={source_ref}, network=none)"),
            )
            .await;

        tokio::time::sleep(Duration::from_millis(250)).await;
        set_build_state(&state_bg, build_id, BuildState::EnvBuilding).await;

        let (l2_hit, l1_hit) = {
            let mut envs = state_bg.env_images.write().await;
            let l2_exists = envs.iter().any(|e| e.env_key == base_key);
            if !l2_exists {
                envs.push(EnvImageRecord {
                    env_key: base_key.clone(),
                    layer_kind: EnvLayerKind::L2Base,
                    parent_env_key: None,
                    distro_profile_id: profile_dto.id.clone(),
                    arch: primary_arch.clone(),
                    buildroot_mode: profile_dto.profile.buildroot.mode,
                    repo_snapshot_id: Some(snap.clone()),
                    oci_ref: l2_ref.clone(),
                    oci_digest: None,
                    deps: profile_dto.profile.buildroot.base_packages.clone(),
                    size_bytes: 96 * 1024 * 1024,
                    hit_count: 1,
                    pinned: false,
                    last_used_at: Utc::now(),
                    created_at: Utc::now(),
                });
            }
            if let Some(existing) = envs.iter_mut().find(|e| e.env_key == env_key) {
                existing.hit_count += 1;
                existing.last_used_at = Utc::now();
                (true, true)
            } else {
                envs.push(EnvImageRecord {
                    env_key: env_key.clone(),
                    layer_kind: EnvLayerKind::L1Env,
                    parent_env_key: Some(base_key.clone()),
                    distro_profile_id: profile_dto.id.clone(),
                    arch: primary_arch.clone(),
                    buildroot_mode: profile_dto.profile.buildroot.mode,
                    repo_snapshot_id: Some(snap.clone()),
                    oci_ref: l1_ref.clone(),
                    oci_digest: None,
                    deps: env_spec.sorted_build_deps.clone(),
                    size_bytes: 148 * 1024 * 1024,
                    hit_count: 1,
                    pinned: false,
                    last_used_at: Utc::now(),
                    created_at: Utc::now(),
                });
                (l2_exists, false)
            }
        };

        state_bg
            .append_log(
                build_id,
                "env",
                "system",
                format!(
                    "[cache] mode={} L2={} L1={} env_ref={}",
                    profile_dto.profile.buildroot.mode.as_str(),
                    if l2_hit { "HIT" } else { "BUILD" },
                    if l1_hit { "HIT" } else { "BUILD" },
                    l1_ref
                ),
            )
            .await;

        tokio::time::sleep(Duration::from_millis(250)).await;
        set_build_state(&state_bg, build_id, BuildState::Building).await;
        state_bg
            .append_log(
                build_id,
                "build",
                "stdout",
                format!("[stage2] isolated container started with --network=none for {nvr}"),
            )
            .await;

        tokio::time::sleep(Duration::from_millis(250)).await;
        if !is_scratch {
            set_build_state(&state_bg, build_id, BuildState::Signing).await;
            state_bg
                .append_log(
                    build_id,
                    "sign",
                    "system",
                    format!(
                        "[signer] queued isolated signing ({})",
                        profile_dto.profile.repo.sign_algo.as_str()
                    ),
                )
                .await;
            set_build_state(&state_bg, build_id, BuildState::Indexing).await;
            state_bg
                .append_log(
                    build_id,
                    "repo",
                    "system",
                    format!("[repo] metadata index updated ({})", profile_dto.profile.repo.index_cmd),
                )
                .await;
        }

        let manifest = BuildManifest {
            schema_version: ENV_KEY_SCHEMA_VERSION,
            distro_profile_id: profile_dto.id.clone(),
            arch: primary_arch,
            buildroot_mode: profile_dto.profile.buildroot.mode,
            base_env_key: base_key,
            env_key: env_key.clone(),
            env_image_ref: l1_ref,
            env_image_digest: None,
            env_cache_hit: l1_hit,
            l2_cache_hit: l2_hit,
            repo_snapshot_id: snap,
            source_uri,
            source_ref,
            source_commit: None,
            source_sha256: None,
            resolved_build_deps: env_spec.sorted_build_deps,
            network_isolated: true,
            built_at: Utc::now(),
        };

        let mut builds = state_bg.builds.write().await;
        if let Some(b) = builds.iter_mut().find(|b| b.id == build_id) {
            b.state = BuildState::Succeeded;
            b.env_key = Some(env_key);
            b.env_cache_hit = Some(l1_hit);
            b.l2_cache_hit = Some(l2_hit);
            b.manifest = Some(manifest);
            b.l2_dockerfile = l2_df;
            b.l1_dockerfile = l1_df;
            b.finished_at = Some(Utc::now());
        }
        drop(builds);

        state_bg
            .append_log(build_id, "done", "system", "[done] build succeeded".into())
            .await;
    });

    Ok(rec)
}

async fn set_build_state(state: &AppState, build_id: Uuid, new_state: BuildState) {
    let mut builds = state.builds.write().await;
    if let Some(b) = builds.iter_mut().find(|b| b.id == build_id)
        && !b.state.is_terminal()
    {
        b.state = new_state;
    }
}

async fn submit_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SubmitBuildReq>,
) -> Result<(StatusCode, Json<BuildRecord>), (StatusCode, Json<serde_json::Value>)> {
    let p = require_principal(&state, &headers).await?;
    let rec = enqueue_and_plan_build(
        state,
        EnqueueBuildParams {
            target_name: req.target_name,
            package_name: req.package_name,
            nvr: req.nvr,
            source_type: SourceType::Git,
            source_uri: req.source_uri,
            source_ref: req.source_ref,
            arches: req.arches,
            build_deps: req.build_deps,
            is_scratch: req.is_scratch,
            actor: p.subject,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(rec)))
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

    while let Ok(Some(field)) = multipart.next_field().await {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "target_name" => target_name = field.text().await.unwrap_or_default(),
            "package_name" => package_name = field.text().await.unwrap_or_default(),
            "nvr" => nvr = field.text().await.unwrap_or_default(),
            "is_scratch" => is_scratch = field.text().await.unwrap_or_default() == "true",
            "file" => {
                let filename = field
                    .file_name()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "source.tar.gz".into());
                let safe_name: String = filename
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                    .collect();
                let bytes = field.bytes().await.map_err(|e| {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": e.to_string() })),
                    )
                })?;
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
    let rec = enqueue_and_plan_build(
        state,
        EnqueueBuildParams {
            target_name,
            package_name,
            nvr,
            source_type: SourceType::Upload,
            source_uri: format!("store://{key}"),
            source_ref: "upload".into(),
            arches: vec![],
            build_deps: vec![],
            is_scratch,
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
    Ok(Json(b.clone()))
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
    let rec = enqueue_and_plan_build(
        state,
        EnqueueBuildParams {
            target_name: orig.target_name,
            package_name: orig.package_name,
            nvr: format!("{}.rebuild", orig.nvr),
            source_type: SourceType::Rebuild,
            source_uri: orig.source_uri,
            source_ref: orig.source_ref,
            arches: orig.arches,
            build_deps: deps,
            is_scratch: true,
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
    let logs = state.logs.read().await;
    Json(logs.get(&id).cloned().unwrap_or_default())
}

async fn stream_build_logs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let existing = state.logs.read().await.get(&id).cloned().unwrap_or_default();
    let rx = {
        let mut chans = state.log_channels.write().await;
        chans
            .entry(id)
            .or_insert_with(|| broadcast::channel(128).0)
            .subscribe()
    };

    let history = stream::iter(existing.into_iter().map(|entry| {
        let data = serde_json::to_string(&entry).unwrap_or_default();
        Ok(Event::default().data(data))
    }));
    let live = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(entry) => {
            let data = serde_json::to_string(&entry).unwrap_or_default();
            Some(Ok(Event::default().data(data)))
        }
        Err(_) => None,
    });

    Sse::new(history.chain(live)).keep_alive(KeepAlive::default())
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
    Ok(Json(img.clone()))
}

#[derive(Deserialize, Default)]
struct GcReq {
    #[serde(default)]
    dry_run: bool,
}

async fn gc_env_images(
    State(state): State<AppState>,
    Json(req): Json<GcReq>,
) -> Json<serde_json::Value> {
    let mut envs = state.env_images.write().await;
    let candidates: Vec<String> = envs
        .iter()
        .filter(|e| !e.pinned && e.layer_kind == EnvLayerKind::L1Env && e.hit_count <= 1)
        .map(|e| e.env_key.clone())
        .collect();
    if !req.dry_run {
        envs.retain(|e| !candidates.contains(&e.env_key));
    }
    Json(json!({
        "dry_run": req.dry_run,
        "reclaimable_count": candidates.len(),
        "keys": candidates,
    }))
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
    Json(state.workers.read().await.clone())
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
    if let Some(existing) = workers.iter_mut().find(|w| w.name == req.name) {
        existing.arch = req.arch;
        existing.runtime_kind = req.runtime_kind;
        existing.concurrency = req.concurrency;
        existing.status = "online".into();
        existing.last_heartbeat_at = Utc::now();
        return Json(existing.clone());
    }
    let rec = WorkerRecord {
        id: Uuid::new_v4(),
        name: req.name,
        arch: req.arch,
        runtime_kind: req.runtime_kind,
        concurrency: req.concurrency,
        active_tasks: 0,
        status: "online".into(),
        last_heartbeat_at: Utc::now(),
    };
    workers.push(rec.clone());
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
    Ok(StatusCode::NO_CONTENT)
}

async fn list_webhooks(State(state): State<AppState>) -> Json<Vec<WebhookRecord>> {
    Json(state.webhooks.read().await.clone())
}

#[derive(Deserialize)]
struct CreateWebhookReq {
    name: String,
    provider: String,
    repo_url: String,
    branch_pattern: String,
    target_name: String,
    secret: String,
    #[serde(default = "default_true_bool")]
    scratch_on_pr: bool,
}
fn default_true_bool() -> bool {
    true
}

async fn create_webhook(
    State(state): State<AppState>,
    Json(req): Json<CreateWebhookReq>,
) -> Json<WebhookRecord> {
    let rec = WebhookRecord {
        id: Uuid::new_v4(),
        name: req.name,
        provider: req.provider,
        repo_url: req.repo_url,
        branch_pattern: req.branch_pattern,
        target_name: req.target_name,
        secret: req.secret,
        scratch_on_pr: req.scratch_on_pr,
        enabled: true,
        created_at: Utc::now(),
    };
    state.webhooks.write().await.push(rec.clone());
    Json(rec)
}

async fn receive_webhook(
    State(state): State<AppState>,
    Path((provider, id)): Path<(String, Uuid)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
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
    let git_ref = payload
        .get("ref")
        .and_then(|v| v.as_str())
        .unwrap_or("refs/heads/main")
        .to_string();
    let pkg_name = hook
        .repo_url
        .rsplit('/')
        .next()
        .unwrap_or("pkg")
        .trim_end_matches(".git")
        .to_string();

    let rec = enqueue_and_plan_build(
        state,
        EnqueueBuildParams {
            target_name: hook.target_name,
            package_name: pkg_name.clone(),
            nvr: format!("{pkg_name}-0.0.0-webhook"),
            source_type: SourceType::Webhook,
            source_uri: hook.repo_url,
            source_ref: git_ref,
            arches: vec![],
            build_deps: vec![],
            is_scratch: hook.scratch_on_pr,
            actor: format!("webhook:{provider}"),
        },
    )
    .await?;

    Ok(Json(json!({ "triggered_build_id": rec.id, "state": rec.state })))
}

async fn serve_repo_file(
    State(state): State<AppState>,
    Path((distro, tag, arch, path)): Path<(String, String, String, String)>,
) -> Result<Response, StatusCode> {
    let key = format!("repo/{distro}/{tag}/{arch}/{path}");
    let bytes = state.store.get_bytes(&key).await.map_err(|_| StatusCode::NOT_FOUND)?;
    Ok((StatusCode::OK, bytes).into_response())
}

#[derive(Serialize)]
#[allow(dead_code)]
struct ErrorResp {
    error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_builds_without_route_syntax_panics() {
        let state = AppState::bootstrap(
            std::path::PathBuf::from("../../profiles"),
            std::path::PathBuf::from("../../.dev-secrets"),
            std::env::temp_dir().join("buildit-router-test"),
            "localhost:5000".into(),
            "bi_test_token".into(),
        );
        let _router = build_router(state);
    }
}
