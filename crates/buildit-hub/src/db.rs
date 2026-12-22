//! PostgreSQL persistence layer aligned with `migrations/0001_init.sql`,
//! `0002_packages.sql`, and `0003_p1_p2.sql`.
//! Activated when `BUILDIT_DATABASE_URL` is configured.

use std::collections::BTreeMap;

use buildit_core::{
    BuildManifest, BuildState, BuildrootMode, CompileCacheMode, DistroProfile, EnvImageRecord,
    EnvLayerKind, ExternalRepoDigest, InstalledPackage, InternalRepoDef, LogEntry,
    RepoSnapshotRecord, Role, SourcePrepOverride, SourceType,
};
use buildit_distro::parse_and_validate_profile;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use tracing::{info, warn};
use uuid::Uuid;

use crate::observability::MirrorRecord;
use crate::orchestration::{
    ChainBuildRecord, ChainNodeRecord, MassRebuildRecord, MassRebuildWave,
};
use crate::repro::{ArtifactReproDiff, ReproReport};
use crate::state::{
    ApiTokenRecord, AuditLogEntry, BuildArtifactDto, BuildRecord, BuildTaskRecord, PackageRecord,
    ProfileDto, TagPackageRecord, TagRecord, TargetRecord, WebSessionRecord, WebhookRecord,
    WorkerRecord,
};

const MIGRATION_0001: &str = include_str!("../../../migrations/0001_init.sql");
const MIGRATION_0002: &str = include_str!("../../../migrations/0002_packages.sql");
const MIGRATION_0003: &str = include_str!("../../../migrations/0003_p1_p2.sql");
const MIGRATION_0004: &str =
    include_str!("../../../migrations/0004_repo_snapshots_and_inventory.sql");
const MIGRATION_0005: &str =
    include_str!("../../../migrations/0005_build_logs_and_worker_cleanup.sql");
const MIGRATION_0006: &str =
    include_str!("../../../migrations/0006_generic_source_prep_and_webhooks.sql");
const MIGRATION_0007: &str = include_str!("../../../migrations/0007_unified_tasks.sql");
const MIGRATION_0008: &str = include_str!("../../../migrations/0008_webhooks_v2.sql");
const MIGRATION_0009: &str = include_str!("../../../migrations/0009_auth_sessions.sql");

#[derive(Clone)]
pub struct Db {
    pool: PgPool,
}

impl Db {
    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(database_url)
            .await?;
        let db = Self { pool };
        db.run_migrations().await?;
        info!("connected to PostgreSQL database and verified migrations");
        Ok(db)
    }

    pub async fn run_migrations(&self) -> Result<(), sqlx::Error> {
        for (name, sql) in [
            ("0001_init.sql", MIGRATION_0001),
            ("0002_packages.sql", MIGRATION_0002),
            ("0003_p1_p2.sql", MIGRATION_0003),
            ("0004_repo_snapshots_and_inventory.sql", MIGRATION_0004),
            ("0005_build_logs_and_worker_cleanup.sql", MIGRATION_0005),
            ("0006_generic_source_prep_and_webhooks.sql", MIGRATION_0006),
            ("0007_unified_tasks.sql", MIGRATION_0007),
            ("0008_webhooks_v2.sql", MIGRATION_0008),
            ("0009_auth_sessions.sql", MIGRATION_0009),
        ] {
            if let Err(e) = sqlx::raw_sql(sql).execute(&self.pool).await {
                warn!(migration = name, error = %e, "migration execution returned error");
                return Err(e);
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn ping(&self) -> bool {
        sqlx::query("SELECT 1").execute(&self.pool).await.is_ok()
    }

    pub async fn upsert_worker(
        &self,
        id: Uuid,
        name: &str,
        arch: &str,
        runtime_kind: &str,
        concurrency: i32,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO workers (id, name, arch, runtime_kind, concurrency, status, last_heartbeat_at)
            VALUES ($1, $2, $3, $4, $5, 'online', now())
            ON CONFLICT (name) DO UPDATE SET
                arch = EXCLUDED.arch,
                runtime_kind = EXCLUDED.runtime_kind,
                concurrency = EXCLUDED.concurrency,
                status = 'online',
                last_heartbeat_at = now()
            "#,
        )
        .bind(id)
        .bind(name)
        .bind(arch)
        .bind(runtime_kind)
        .bind(concurrency)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn heartbeat_worker(&self, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE workers SET status = 'online', last_heartbeat_at = now() WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_worker(&self, id: Uuid) -> Result<bool, sqlx::Error> {
        let res = sqlx::query("DELETE FROM workers WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn insert_build_log(
        &self,
        build_id: Option<Uuid>,
        task_id: Option<Uuid>,
        stage: &str,
        stream: &str,
        line: &str,
        created_at: DateTime<Utc>,
    ) -> Result<u64, sqlx::Error> {
        let normalized_stream = match stream {
            "stdout" | "stderr" | "system" => stream,
            _ => "stdout",
        };
        let row = sqlx::query(
            r#"
            INSERT INTO task_logs (task_id, build_id, stage, stream, line, created_at)
            VALUES ($1, $2, $3, $4, $5, $6)
            RETURNING id
            "#,
        )
        .bind(task_id)
        .bind(build_id)
        .bind(stage)
        .bind(normalized_stream)
        .bind(line)
        .bind(created_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get::<i64, _>("id").max(0) as u64)
    }

    pub async fn load_task_logs(&self, task_id: Uuid) -> Result<Vec<LogEntry>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT id, stage, stream, line, created_at
            FROM task_logs
            WHERE task_id = $1
            ORDER BY id ASC
            "#,
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| LogEntry {
                id: r.get::<i64, _>("id").max(0) as u64,
                stage: r.get("stage"),
                stream: r.get("stream"),
                line: r.get("line"),
                timestamp: r.get("created_at"),
            })
            .collect())
    }

    pub async fn load_build_logs(&self, build_id: Uuid) -> Result<Vec<LogEntry>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT id, stage, stream, line, created_at
            FROM task_logs
            WHERE build_id = $1
            ORDER BY id ASC
            "#,
        )
        .bind(build_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| LogEntry {
                id: r.get::<i64, _>("id").max(0) as u64,
                stage: r.get("stage"),
                stream: r.get("stream"),
                line: r.get("line"),
                timestamp: r.get("created_at"),
            })
            .collect())
    }

    pub async fn record_audit(
        &self,
        actor: &str,
        action: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO audit_logs (actor, action, resource_type, resource_id) VALUES ($1, $2, $3, $4)",
        )
        .bind(actor)
        .bind(action)
        .bind(resource_type)
        .bind(resource_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_profile(
        &self,
        id: &str,
        profile: &DistroProfile,
        profile_yaml: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO distro_profiles (id, distro_id, version, family, display_name, buildroot_mode, arches, profile_yaml, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now())
            ON CONFLICT (id) DO UPDATE SET
                display_name = EXCLUDED.display_name,
                buildroot_mode = EXCLUDED.buildroot_mode,
                arches = EXCLUDED.arches,
                profile_yaml = EXCLUDED.profile_yaml,
                updated_at = now()
            "#,
        )
        .bind(id)
        .bind(&profile.id)
        .bind(&profile.version)
        .bind(profile.family.as_str())
        .bind(&profile.display_name)
        .bind(profile.buildroot.mode.as_str())
        .bind(&profile.arches)
        .bind(profile_yaml)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_tag(&self, tag: &TagRecord) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO tags (id, name, distro_profile_id, locked, description, is_side_tag, base_tag, merged_at, archived)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (name) DO UPDATE SET
                distro_profile_id = EXCLUDED.distro_profile_id,
                locked = EXCLUDED.locked,
                description = EXCLUDED.description,
                is_side_tag = EXCLUDED.is_side_tag,
                base_tag = EXCLUDED.base_tag,
                merged_at = EXCLUDED.merged_at,
                archived = EXCLUDED.archived
            "#,
        )
        .bind(tag.id)
        .bind(&tag.name)
        .bind(&tag.distro_profile_id)
        .bind(tag.locked)
        .bind(&tag.description)
        .bind(tag.is_side_tag)
        .bind(&tag.base_tag)
        .bind(tag.merged_at)
        .bind(tag.archived)
        .execute(&self.pool)
        .await?;

        // Sync tag_inheritances
        if let Some(child_id) = self.tag_id_by_name(&tag.name).await? {
            sqlx::query("DELETE FROM tag_inheritances WHERE child_tag_id = $1")
                .bind(child_id)
                .execute(&self.pool)
                .await?;
            for (idx, parent_name) in tag.parent_tags.iter().enumerate() {
                if let Some(parent_id) = self.tag_id_by_name(parent_name).await?
                    && parent_id != child_id
                {
                    let _ = sqlx::query(
                        r#"
                        INSERT INTO tag_inheritances (child_tag_id, parent_tag_id, priority)
                        VALUES ($1, $2, $3)
                        ON CONFLICT (child_tag_id, parent_tag_id) DO UPDATE SET priority = EXCLUDED.priority
                        "#,
                    )
                    .bind(child_id)
                    .bind(parent_id)
                    .bind((idx as i32 + 1) * 10)
                    .execute(&self.pool)
                    .await;
                }
            }
        }
        Ok(())
    }

    async fn tag_id_by_name(&self, name: &str) -> Result<Option<Uuid>, sqlx::Error> {
        let row = sqlx::query("SELECT id FROM tags WHERE name = $1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get::<Uuid, _>("id")))
    }

    pub async fn upsert_target(&self, target: &TargetRecord) -> Result<(), sqlx::Error> {
        let Some(build_tag_id) = self.tag_id_by_name(&target.build_tag).await? else {
            return Ok(());
        };
        let Some(dest_tag_id) = self.tag_id_by_name(&target.dest_tag).await? else {
            return Ok(());
        };
        sqlx::query(
            r#"
            INSERT INTO targets (id, name, distro_profile_id, build_tag_id, dest_tag_id, enabled_arches)
            VALUES ($1, $2, $3, $4, $5, $6)
            ON CONFLICT (name) DO UPDATE SET
                distro_profile_id = EXCLUDED.distro_profile_id,
                build_tag_id = EXCLUDED.build_tag_id,
                dest_tag_id = EXCLUDED.dest_tag_id,
                enabled_arches = EXCLUDED.enabled_arches
            "#,
        )
        .bind(target.id)
        .bind(&target.name)
        .bind(&target.distro_profile_id)
        .bind(build_tag_id)
        .bind(dest_tag_id)
        .bind(&target.enabled_arches)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_package(
        &self,
        id: Uuid,
        name: &str,
        description: &str,
        upstream_repo_url: &str,
        default_ref: &str,
        owner: &str,
        source_prep: &BTreeMap<String, SourcePrepOverride>,
    ) -> Result<(), sqlx::Error> {
        let source_prep_json = serde_json::to_value(source_prep).unwrap_or_else(|_| serde_json::json!({}));
        sqlx::query(
            r#"
            INSERT INTO packages (
                id, name, description, upstream_repo_url, default_ref, owner, source_prep_json
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (name) DO UPDATE SET
                description = EXCLUDED.description,
                upstream_repo_url = EXCLUDED.upstream_repo_url,
                default_ref = EXCLUDED.default_ref,
                owner = EXCLUDED.owner,
                source_prep_json = EXCLUDED.source_prep_json
            "#,
        )
        .bind(id)
        .bind(name)
        .bind(description)
        .bind(upstream_repo_url)
        .bind(default_ref)
        .bind(owner)
        .bind(source_prep_json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_tag_package(&self, rec: &TagPackageRecord) -> Result<(), sqlx::Error> {
        let Some(tag_id) = self.tag_id_by_name(&rec.tag_name).await? else {
            return Ok(());
        };
        let pkg_row = sqlx::query("SELECT id FROM packages WHERE name = $1")
            .bind(&rec.package_name)
            .fetch_optional(&self.pool)
            .await?;
        let Some(pkg_id) = pkg_row.map(|r| r.get::<Uuid, _>("id")) else {
            return Ok(());
        };
        sqlx::query(
            r#"
            INSERT INTO tag_packages (tag_id, package_id, owner, blocked, added_at)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (tag_id, package_id) DO UPDATE SET
                owner = EXCLUDED.owner,
                blocked = EXCLUDED.blocked
            "#,
        )
        .bind(tag_id)
        .bind(pkg_id)
        .bind(&rec.owner)
        .bind(rec.blocked)
        .bind(rec.added_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_env_image(&self, img: &EnvImageRecord) -> Result<(), sqlx::Error> {
        let mut deduped_pkgs = img.installed_packages.clone();
        InstalledPackage::deduplicate(&mut deduped_pkgs);
        let deps_json = serde_json::to_value(&img.deps).unwrap_or_else(|_| serde_json::json!([]));
        let installed_json =
            serde_json::to_value(&deduped_pkgs).unwrap_or_else(|_| serde_json::json!([]));
        let layer_kind = match img.layer_kind {
            EnvLayerKind::Base => "base",
            EnvLayerKind::Buildroot => "buildroot",
        };
        sqlx::query(
            r#"
            INSERT INTO env_images (
                env_key, layer_kind, parent_env_key, distro_profile_id, arch,
                buildroot_mode, env_repo_snapshot_id, oci_ref, oci_digest, deps_json,
                installed_packages_json, size_bytes, hit_count, pinned, last_used_at, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
            ON CONFLICT (env_key) DO UPDATE SET
                env_repo_snapshot_id = COALESCE(EXCLUDED.env_repo_snapshot_id, env_images.env_repo_snapshot_id),
                oci_digest = COALESCE(EXCLUDED.oci_digest, env_images.oci_digest),
                installed_packages_json = CASE
                    WHEN jsonb_array_length(EXCLUDED.installed_packages_json) > 0
                    THEN EXCLUDED.installed_packages_json
                    ELSE env_images.installed_packages_json
                END,
                size_bytes = CASE WHEN EXCLUDED.size_bytes > 0 THEN EXCLUDED.size_bytes ELSE env_images.size_bytes END,
                hit_count = EXCLUDED.hit_count,
                pinned = EXCLUDED.pinned,
                last_used_at = EXCLUDED.last_used_at
            "#,
        )
        .bind(&img.env_key)
        .bind(layer_kind)
        .bind(&img.parent_env_key)
        .bind(&img.distro_profile_id)
        .bind(&img.arch)
        .bind(img.buildroot_mode.as_str())
        .bind(&img.repo_snapshot_id)
        .bind(&img.oci_ref)
        .bind(&img.oci_digest)
        .bind(deps_json)
        .bind(installed_json)
        .bind(img.size_bytes as i64)
        .bind(img.hit_count as i64)
        .bind(img.pinned)
        .bind(img.last_used_at)
        .bind(img.created_at)
        .execute(&self.pool)
        .await?;

        if !deduped_pkgs.is_empty() {
            sqlx::query("DELETE FROM env_image_packages WHERE env_key = $1")
                .bind(&img.env_key)
                .execute(&self.pool)
                .await?;
            for pkg in &deduped_pkgs {
                sqlx::query(
                    r#"
                    INSERT INTO env_image_packages (
                        env_key, name, epoch, version, release, arch, checksum, source
                    )
                    VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                    ON CONFLICT (env_key, name, epoch, version, release, arch) DO UPDATE SET
                        checksum = EXCLUDED.checksum,
                        source = EXCLUDED.source
                    "#,
                )
                .bind(&img.env_key)
                .bind(&pkg.name)
                .bind(pkg.epoch.as_deref().unwrap_or(""))
                .bind(&pkg.version)
                .bind(pkg.release.as_deref().unwrap_or(""))
                .bind(pkg.arch.as_deref().unwrap_or(""))
                .bind(pkg.checksum.as_deref().unwrap_or(""))
                .bind(pkg.source.as_str())
                .execute(&self.pool)
                .await?;
            }
        }
        Ok(())
    }

    pub async fn delete_env_image(&self, env_key: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM env_image_packages WHERE env_key = $1")
            .bind(env_key)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM env_images WHERE env_key = $1")
            .bind(env_key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn upsert_repo_snapshot(&self, snap: &RepoSnapshotRecord) -> Result<(), sqlx::Error> {
        let ext_json =
            serde_json::to_value(&snap.external_repos).unwrap_or_else(|_| serde_json::json!([]));
        let int_json =
            serde_json::to_value(&snap.internal_repos).unwrap_or_else(|_| serde_json::json!([]));
        sqlx::query(
            r#"
            INSERT INTO env_repo_snapshots (
                id, base_snapshot_id, distro_profile_id, tag_name, arch,
                external_repos_json, internal_repos_json, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(&snap.id)
        .bind(&snap.base_snapshot_id)
        .bind(&snap.distro_profile_id)
        .bind(&snap.tag_name)
        .bind(&snap.arch)
        .bind(ext_json)
        .bind(int_json)
        .bind(snap.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn load_repo_snapshots(&self) -> Result<Vec<RepoSnapshotRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT id, base_snapshot_id, distro_profile_id, tag_name, arch,
                   external_repos_json, internal_repos_json, created_at
            FROM env_repo_snapshots
            ORDER BY created_at DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let ext_val: serde_json::Value = r.get("external_repos_json");
                let int_val: serde_json::Value = r.get("internal_repos_json");
                let external_repos: Vec<ExternalRepoDigest> =
                    serde_json::from_value(ext_val).unwrap_or_default();
                let internal_repos: Vec<InternalRepoDef> =
                    serde_json::from_value(int_val).unwrap_or_default();
                RepoSnapshotRecord {
                    id: r.get("id"),
                    base_snapshot_id: r.get("base_snapshot_id"),
                    distro_profile_id: r.get("distro_profile_id"),
                    tag_name: r.get("tag_name"),
                    arch: r.get("arch"),
                    external_repos,
                    internal_repos,
                    created_at: r.get("created_at"),
                }
            })
            .collect())
    }

    pub async fn upsert_build(&self, b: &BuildRecord) -> Result<(), sqlx::Error> {
        let target_row = sqlx::query("SELECT id FROM targets WHERE name = $1")
            .bind(&b.target_name)
            .fetch_optional(&self.pool)
            .await?;
        let Some(target_id) = target_row.map(|r| r.get::<Uuid, _>("id")) else {
            return Ok(());
        };
        let source_type = match b.source_type {
            SourceType::Git => "git",
            SourceType::Upload => "upload",
            SourceType::Webhook => "webhook",
            SourceType::Rebuild => "rebuild",
        };
        let manifest_json = b
            .manifest
            .as_ref()
            .and_then(|m| serde_json::to_value(m).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let artifacts_json =
            serde_json::to_value(&b.artifacts).unwrap_or_else(|_| serde_json::json!([]));

        sqlx::query(
            r#"
            INSERT INTO builds (
                id, target_id, distro_profile_id, package_id, package_name, nvr, is_scratch,
                source_type, source_uri, source_ref, source_commit, arches, tags,
                env_key, env_cache_hit, base_cache_hit, state, error_summary,
                manifest_json, artifacts_json, repo_index_sha256,
                base_dockerfile, buildroot_dockerfile, compile_cache_mode, created_by, created_at, finished_at
            )
            VALUES (
                $1, $2, $3, $4, $5, $6, $7,
                $8, $9, $10, $11, $12, $13,
                $14, $15, $16, $17, $18,
                $19, $20, $21,
                $22, $23, $24, $25, $26, $27
            )
            ON CONFLICT (id) DO UPDATE SET
                nvr = EXCLUDED.nvr,
                source_commit = EXCLUDED.source_commit,
                tags = EXCLUDED.tags,
                env_key = EXCLUDED.env_key,
                env_cache_hit = EXCLUDED.env_cache_hit,
                base_cache_hit = EXCLUDED.base_cache_hit,
                state = EXCLUDED.state,
                error_summary = EXCLUDED.error_summary,
                manifest_json = EXCLUDED.manifest_json,
                artifacts_json = EXCLUDED.artifacts_json,
                repo_index_sha256 = EXCLUDED.repo_index_sha256,
                base_dockerfile = EXCLUDED.base_dockerfile,
                buildroot_dockerfile = EXCLUDED.buildroot_dockerfile,
                compile_cache_mode = EXCLUDED.compile_cache_mode,
                finished_at = EXCLUDED.finished_at
            "#,
        )
        .bind(b.id)
        .bind(target_id)
        .bind(&b.distro_profile_id)
        .bind(b.package_id)
        .bind(&b.package_name)
        .bind(&b.nvr)
        .bind(b.is_scratch)
        .bind(source_type)
        .bind(&b.source_uri)
        .bind(&b.source_ref)
        .bind(&b.source_commit)
        .bind(&b.arches)
        .bind(&b.tags)
        .bind(&b.env_key)
        .bind(b.env_cache_hit)
        .bind(b.base_cache_hit)
        .bind(b.state.as_str())
        .bind(&b.error_summary)
        .bind(manifest_json)
        .bind(artifacts_json)
        .bind(&b.repo_index_sha256)
        .bind(&b.base_dockerfile)
        .bind(&b.buildroot_dockerfile)
        .bind(b.compile_cache_mode.as_str())
        .bind(&b.created_by)
        .bind(b.created_at)
        .bind(b.finished_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_task(&self, t: &BuildTaskRecord) -> Result<(), sqlx::Error> {
        let mut payload_json = match &t.payload_json {
            serde_json::Value::Object(map) => serde_json::Value::Object(map.clone()),
            _ => serde_json::json!({}),
        };
        if let serde_json::Value::Object(map) = &mut payload_json {
            if let Some(sp) = &t.source_prep {
                map.insert("source_prep".into(), serde_json::to_value(sp).unwrap_or_default());
            }
            if let Some(pe) = &t.pinned_env {
                map.insert("pinned_env".into(), serde_json::to_value(pe).unwrap_or_default());
            }
            if t.skip_prep {
                map.insert("skip_prep".into(), serde_json::Value::Bool(true));
            }
        }
        sqlx::query(
            r#"
            INSERT INTO tasks (
                id, build_id, parent_task_id, kind, method, owner, label, stage, arch, state,
                assigned_worker_id, lease_expires_at, error_message, extra_deps,
                payload_json, result_json, created_at, started_at, finished_at, updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, now())
            ON CONFLICT (id) DO UPDATE SET
                parent_task_id = EXCLUDED.parent_task_id,
                kind = EXCLUDED.kind,
                method = EXCLUDED.method,
                owner = EXCLUDED.owner,
                label = EXCLUDED.label,
                stage = EXCLUDED.stage,
                state = EXCLUDED.state,
                assigned_worker_id = EXCLUDED.assigned_worker_id,
                lease_expires_at = EXCLUDED.lease_expires_at,
                error_message = EXCLUDED.error_message,
                payload_json = EXCLUDED.payload_json,
                result_json = EXCLUDED.result_json,
                started_at = EXCLUDED.started_at,
                finished_at = EXCLUDED.finished_at,
                updated_at = now()
            "#,
        )
        .bind(t.id)
        .bind(t.build_id)
        .bind(t.parent_task_id)
        .bind(&t.kind)
        .bind(&t.method)
        .bind(&t.owner)
        .bind(&t.label)
        .bind(&t.stage)
        .bind(&t.arch)
        .bind(&t.state)
        .bind(t.worker_id)
        .bind(t.lease_expires_at)
        .bind(&t.error_message)
        .bind(&t.extra_deps)
        .bind(payload_json)
        .bind(&t.result_json)
        .bind(t.created_at)
        .bind(t.started_at)
        .bind(t.finished_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_webhook(&self, w: &WebhookRecord) -> Result<(), sqlx::Error> {
        let target_row = sqlx::query("SELECT id FROM targets WHERE name = $1")
            .bind(&w.target_name)
            .fetch_optional(&self.pool)
            .await?;
        let Some(target_id) = target_row.map(|r| r.get::<Uuid, _>("id")) else {
            return Ok(());
        };
        let secret_hash = hex::encode(Sha256::digest(w.secret.as_bytes()));
        sqlx::query(
            r#"
            INSERT INTO webhooks (
                id, name, provider, repo_url, package_name, api_base_url, branch_pattern,
                target_id, target_name, secret_hash, secret_plain, status_token,
                scratch_on_pr, scratch_on_push, enabled, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
            ON CONFLICT (id) DO UPDATE SET
                name = EXCLUDED.name,
                provider = EXCLUDED.provider,
                repo_url = EXCLUDED.repo_url,
                package_name = EXCLUDED.package_name,
                api_base_url = EXCLUDED.api_base_url,
                branch_pattern = EXCLUDED.branch_pattern,
                target_id = EXCLUDED.target_id,
                target_name = EXCLUDED.target_name,
                secret_hash = EXCLUDED.secret_hash,
                secret_plain = EXCLUDED.secret_plain,
                status_token = EXCLUDED.status_token,
                scratch_on_pr = EXCLUDED.scratch_on_pr,
                scratch_on_push = EXCLUDED.scratch_on_push,
                enabled = EXCLUDED.enabled
            "#,
        )
        .bind(w.id)
        .bind(&w.name)
        .bind(&w.provider)
        .bind(&w.repo_url)
        .bind(&w.package_name)
        .bind(&w.api_base_url)
        .bind(&w.branch_pattern)
        .bind(target_id)
        .bind(&w.target_name)
        .bind(secret_hash)
        .bind(&w.secret)
        .bind(&w.status_token)
        .bind(w.scratch_on_pr)
        .bind(w.scratch_on_push)
        .bind(w.enabled)
        .bind(w.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_webhook(&self, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM webhooks WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ---- Hydration queries on startup ----

    pub async fn load_profiles(&self) -> Result<Vec<ProfileDto>, sqlx::Error> {
        let rows = sqlx::query("SELECT profile_yaml FROM distro_profiles ORDER BY id ASC")
            .fetch_all(&self.pool)
            .await?;
        let mut out = Vec::new();
        for row in rows {
            let yaml: String = row.get("profile_yaml");
            if let Ok(parsed) = parse_and_validate_profile(&yaml) {
                out.push(ProfileDto::from_profile(yaml, parsed));
            }
        }
        Ok(out)
    }

    pub async fn load_tags(&self) -> Result<Vec<TagRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT t.id, t.name, t.distro_profile_id, t.locked, t.description,
                   t.is_side_tag, t.base_tag, t.merged_at, t.archived,
                   COALESCE(
                       ARRAY(
                           SELECT pt.name
                           FROM tag_inheritances ti
                           JOIN tags pt ON pt.id = ti.parent_tag_id
                           WHERE ti.child_tag_id = t.id
                           ORDER BY ti.priority ASC
                       ),
                       ARRAY[]::TEXT[]
                   ) AS parent_tags
            FROM tags t
            ORDER BY t.created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| TagRecord {
                id: r.get("id"),
                name: r.get("name"),
                distro_profile_id: r.get("distro_profile_id"),
                parent_tags: r.get("parent_tags"),
                locked: r.get("locked"),
                description: r.get("description"),
                is_side_tag: r.get("is_side_tag"),
                base_tag: r.get("base_tag"),
                merged_at: r.get("merged_at"),
                archived: r.get("archived"),
            })
            .collect())
    }

    pub async fn load_targets(&self) -> Result<Vec<TargetRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT tg.id, tg.name, tg.distro_profile_id, bt.name AS build_tag, dt.name AS dest_tag, tg.enabled_arches
            FROM targets tg
            JOIN tags bt ON bt.id = tg.build_tag_id
            JOIN tags dt ON dt.id = tg.dest_tag_id
            ORDER BY tg.created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| TargetRecord {
                id: r.get("id"),
                name: r.get("name"),
                distro_profile_id: r.get("distro_profile_id"),
                build_tag: r.get("build_tag"),
                dest_tag: r.get("dest_tag"),
                enabled_arches: r.get("enabled_arches"),
            })
            .collect())
    }

    pub async fn load_packages(&self) -> Result<Vec<PackageRecord>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, name, description, upstream_repo_url, default_ref, owner, source_prep_json, created_at FROM packages ORDER BY name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let sp_val: serde_json::Value = r.get("source_prep_json");
                let source_prep = serde_json::from_value(sp_val).unwrap_or_default();
                PackageRecord {
                    id: r.get("id"),
                    name: r.get("name"),
                    description: r.get("description"),
                    upstream_repo_url: r.get("upstream_repo_url"),
                    default_ref: r.get("default_ref"),
                    owner: r.get("owner"),
                    source_prep,
                    created_at: r.get("created_at"),
                }
            })
            .collect())
    }

    pub async fn load_tag_packages(&self) -> Result<Vec<TagPackageRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT t.name AS tag_name, p.name AS package_name, tp.owner, tp.blocked, tp.added_at
            FROM tag_packages tp
            JOIN tags t ON t.id = tp.tag_id
            JOIN packages p ON p.id = tp.package_id
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| TagPackageRecord {
                tag_name: r.get("tag_name"),
                package_name: r.get("package_name"),
                owner: r.get("owner"),
                blocked: r.get("blocked"),
                added_at: r.get("added_at"),
            })
            .collect())
    }

    pub async fn load_env_images(&self) -> Result<Vec<EnvImageRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT env_key, layer_kind, parent_env_key, distro_profile_id, arch,
                   buildroot_mode, env_repo_snapshot_id, oci_ref, oci_digest, deps_json,
                   installed_packages_json, size_bytes, hit_count, pinned, last_used_at, created_at
            FROM env_images
            ORDER BY last_used_at DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let lk: String = r.get("layer_kind");
                let bm: String = r.get("buildroot_mode");
                let deps_val: serde_json::Value = r.get("deps_json");
                let deps: Vec<String> = serde_json::from_value(deps_val).unwrap_or_default();
                let inst_val: serde_json::Value = r.get("installed_packages_json");
                let installed_packages: Vec<InstalledPackage> =
                    serde_json::from_value(inst_val).unwrap_or_default();
                EnvImageRecord {
                    env_key: r.get("env_key"),
                    layer_kind: if lk == "base" {
                        EnvLayerKind::Base
                    } else {
                        EnvLayerKind::Buildroot
                    },
                    parent_env_key: r.get("parent_env_key"),
                    distro_profile_id: r.get("distro_profile_id"),
                    arch: r.get("arch"),
                    buildroot_mode: if bm == "base-image" {
                        BuildrootMode::BaseImage
                    } else {
                        BuildrootMode::RepoScratch
                    },
                    repo_snapshot_id: r.get("env_repo_snapshot_id"),
                    oci_ref: r.get("oci_ref"),
                    oci_digest: r.get("oci_digest"),
                    deps,
                    installed_packages,
                    size_bytes: r.get::<i64, _>("size_bytes").max(0) as u64,
                    hit_count: r.get::<i64, _>("hit_count").max(0) as u64,
                    pinned: r.get("pinned"),
                    last_used_at: r.get("last_used_at"),
                    created_at: r.get("created_at"),
                }
            })
            .collect())
    }

    pub async fn load_builds(&self) -> Result<Vec<BuildRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT b.id, b.package_id, tg.name AS target_name, b.distro_profile_id,
                   b.package_name, b.nvr, b.is_scratch, b.source_type, b.source_uri,
                   b.source_ref, b.source_commit, b.arches, b.tags, b.state,
                   b.env_key, b.env_cache_hit, b.base_cache_hit, b.error_summary,
                   b.manifest_json, b.artifacts_json, b.repo_index_sha256,
                   b.base_dockerfile, b.buildroot_dockerfile, b.compile_cache_mode, b.created_by,
                   b.created_at, b.finished_at
            FROM builds b
            JOIN targets tg ON tg.id = b.target_id
            ORDER BY b.created_at DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let st: String = r.get("source_type");
                let state_str: String = r.get("state");
                let manifest_val: serde_json::Value = r.get("manifest_json");
                let artifacts_val: serde_json::Value = r.get("artifacts_json");
                let manifest: Option<BuildManifest> = serde_json::from_value(manifest_val).ok();
                let artifacts: Vec<BuildArtifactDto> =
                    serde_json::from_value(artifacts_val).unwrap_or_default();
                BuildRecord {
                    id: r.get("id"),
                    package_id: r.get("package_id"),
                    target_name: r.get("target_name"),
                    distro_profile_id: r.get("distro_profile_id"),
                    package_name: r.get("package_name"),
                    nvr: r.get("nvr"),
                    is_scratch: r.get("is_scratch"),
                    source_type: parse_source_type(&st),
                    source_uri: r.get("source_uri"),
                    source_ref: r.get("source_ref"),
                    source_commit: r.get("source_commit"),
                    arches: r.get("arches"),
                    tags: r.get("tags"),
                    state: parse_build_state(&state_str),
                    env_key: r.get("env_key"),
                    env_cache_hit: r.get("env_cache_hit"),
                    base_cache_hit: r.get("base_cache_hit"),
                    error_summary: r.get("error_summary"),
                    manifest,
                    artifacts,
                    repo_index_sha256: r.get("repo_index_sha256"),
                    base_dockerfile: r.get("base_dockerfile"),
                    buildroot_dockerfile: r.get("buildroot_dockerfile"),
                    compile_cache_mode: if r.get::<String, _>("compile_cache_mode") == "fast" {
                        CompileCacheMode::Fast
                    } else {
                        CompileCacheMode::Strict
                    },
                    created_by: r.get("created_by"),
                    created_at: r.get("created_at"),
                    finished_at: r.get("finished_at"),
                }
            })
            .collect())
    }

    pub async fn load_tasks(&self) -> Result<Vec<BuildTaskRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT id, build_id, parent_task_id, kind, method, owner, label, stage, arch, state,
                   assigned_worker_id, lease_expires_at, error_message, extra_deps,
                   payload_json, result_json, created_at, started_at, finished_at
            FROM tasks
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let payload: serde_json::Value = r.get("payload_json");
                let result_json: serde_json::Value = r.get("result_json");
                let source_prep = payload
                    .get("source_prep")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok());
                let pinned_env = payload
                    .get("pinned_env")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok());
                let skip_prep = payload
                    .get("skip_prep")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                BuildTaskRecord {
                    id: r.get("id"),
                    build_id: r.get("build_id"),
                    parent_task_id: r.get("parent_task_id"),
                    kind: r.get("kind"),
                    method: r.get("method"),
                    owner: r.get("owner"),
                    label: r.get("label"),
                    stage: r.get("stage"),
                    arch: r.get("arch"),
                    state: r.get("state"),
                    worker_id: r.get("assigned_worker_id"),
                    lease_expires_at: r.get("lease_expires_at"),
                    payload_json: payload,
                    result_json,
                    error_message: r.get("error_message"),
                    created_at: r.get("created_at"),
                    started_at: r.get("started_at"),
                    finished_at: r.get("finished_at"),
                    extra_deps: r.get("extra_deps"),
                    source_prep,
                    pinned_env,
                    skip_prep,
                }
            })
            .collect())
    }

    pub async fn load_workers(&self) -> Result<Vec<WorkerRecord>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, name, arch, runtime_kind, concurrency, active_tasks, status, last_heartbeat_at FROM workers",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| WorkerRecord {
                id: r.get("id"),
                name: r.get("name"),
                arch: r.get("arch"),
                runtime_kind: r.get("runtime_kind"),
                concurrency: r.get::<i32, _>("concurrency").max(1) as u32,
                active_tasks: r.get::<i32, _>("active_tasks").max(0) as u32,
                status: r.get("status"),
                last_heartbeat_at: r.get("last_heartbeat_at"),
            })
            .collect())
    }

    pub async fn load_webhooks(&self) -> Result<Vec<WebhookRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT w.id, w.name, w.provider, w.repo_url, w.package_name, w.api_base_url, w.branch_pattern,
                   COALESCE(NULLIF(w.target_name, ''), tg.name) AS target_name,
                   w.secret_plain, w.status_token, w.scratch_on_pr, w.scratch_on_push, w.enabled, w.created_at
            FROM webhooks w
            JOIN targets tg ON tg.id = w.target_id
            ORDER BY w.created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| WebhookRecord {
                id: r.get("id"),
                name: r.get("name"),
                provider: r.get("provider"),
                repo_url: r.get("repo_url"),
                package_name: r.get("package_name"),
                api_base_url: r.get("api_base_url"),
                branch_pattern: r.get("branch_pattern"),
                target_name: r.get("target_name"),
                secret: r.get("secret_plain"),
                status_token: r.get("status_token"),
                scratch_on_pr: r.get("scratch_on_pr"),
                scratch_on_push: r.get("scratch_on_push"),
                enabled: r.get("enabled"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    pub async fn upsert_repro_report(&self, r: &ReproReport) -> Result<(), sqlx::Error> {
        let diffs_json =
            serde_json::to_value(&r.artifact_diffs).unwrap_or_else(|_| serde_json::json!([]));
        sqlx::query(
            r#"
            INSERT INTO repro_reports (id, build_id, rebuild_id, reproducible, summary, artifact_diffs_json, diffoscope_output, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(r.id)
        .bind(r.build_id)
        .bind(r.rebuild_id)
        .bind(r.reproducible)
        .bind(&r.summary)
        .bind(diffs_json)
        .bind(&r.diffoscope_output)
        .bind(r.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn load_repro_reports(&self) -> Result<Vec<ReproReport>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, build_id, rebuild_id, reproducible, summary, artifact_diffs_json, diffoscope_output, created_at FROM repro_reports ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let val: serde_json::Value = r.get("artifact_diffs_json");
                let diffs: Vec<ArtifactReproDiff> = serde_json::from_value(val).unwrap_or_default();
                ReproReport {
                    id: r.get("id"),
                    build_id: r.get("build_id"),
                    rebuild_id: r.get("rebuild_id"),
                    reproducible: r.get("reproducible"),
                    summary: r.get("summary"),
                    artifact_diffs: diffs,
                    diffoscope_output: r.get("diffoscope_output"),
                    created_at: r.get("created_at"),
                }
            })
            .collect())
    }

    pub async fn upsert_chain_build(&self, c: &ChainBuildRecord) -> Result<(), sqlx::Error> {
        let nodes_json = serde_json::to_value(&c.nodes).unwrap_or_else(|_| serde_json::json!([]));
        sqlx::query(
            r#"
            INSERT INTO chain_builds (id, name, target_name, state, continue_on_error, nodes_json, created_by, created_at, finished_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (id) DO UPDATE SET
                state = EXCLUDED.state,
                nodes_json = EXCLUDED.nodes_json,
                finished_at = EXCLUDED.finished_at
            "#,
        )
        .bind(c.id)
        .bind(&c.name)
        .bind(&c.target_name)
        .bind(&c.state)
        .bind(c.continue_on_error)
        .bind(nodes_json)
        .bind(&c.created_by)
        .bind(c.created_at)
        .bind(c.finished_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn load_chain_builds(&self) -> Result<Vec<ChainBuildRecord>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, name, target_name, state, continue_on_error, nodes_json, created_by, created_at, finished_at FROM chain_builds ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let val: serde_json::Value = r.get("nodes_json");
                let nodes: Vec<ChainNodeRecord> = serde_json::from_value(val).unwrap_or_default();
                ChainBuildRecord {
                    id: r.get("id"),
                    name: r.get("name"),
                    target_name: r.get("target_name"),
                    state: r.get("state"),
                    continue_on_error: r.get("continue_on_error"),
                    nodes,
                    created_by: r.get("created_by"),
                    created_at: r.get("created_at"),
                    finished_at: r.get("finished_at"),
                }
            })
            .collect())
    }

    pub async fn upsert_mass_rebuild(&self, m: &MassRebuildRecord) -> Result<(), sqlx::Error> {
        let waves_json = serde_json::to_value(&m.waves).unwrap_or_else(|_| serde_json::json!([]));
        sqlx::query(
            r#"
            INSERT INTO mass_rebuilds (id, name, target_name, side_tag, state, waves_json, created_by, created_at, finished_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (id) DO UPDATE SET
                state = EXCLUDED.state,
                waves_json = EXCLUDED.waves_json,
                finished_at = EXCLUDED.finished_at
            "#,
        )
        .bind(m.id)
        .bind(&m.name)
        .bind(&m.target_name)
        .bind(&m.side_tag)
        .bind(&m.state)
        .bind(waves_json)
        .bind(&m.created_by)
        .bind(m.created_at)
        .bind(m.finished_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn load_mass_rebuilds(&self) -> Result<Vec<MassRebuildRecord>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, name, target_name, side_tag, state, waves_json, created_by, created_at, finished_at FROM mass_rebuilds ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let val: serde_json::Value = r.get("waves_json");
                let waves: Vec<MassRebuildWave> = serde_json::from_value(val).unwrap_or_default();
                let total_packages: usize = waves.iter().map(|w| w.packages.len()).sum();
                MassRebuildRecord {
                    id: r.get("id"),
                    name: r.get("name"),
                    target_name: r.get("target_name"),
                    side_tag: r.get("side_tag"),
                    state: r.get("state"),
                    waves,
                    total_packages,
                    succeeded_packages: 0,
                    failed_packages: 0,
                    created_by: r.get("created_by"),
                    created_at: r.get("created_at"),
                    finished_at: r.get("finished_at"),
                }
            })
            .collect())
    }

    pub async fn upsert_mirror(&self, m: &MirrorRecord) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO mirrors (id, name, region, base_url, sync_mode, enabled, last_synced_at, last_status, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (name) DO UPDATE SET
                region = EXCLUDED.region,
                base_url = EXCLUDED.base_url,
                sync_mode = EXCLUDED.sync_mode,
                enabled = EXCLUDED.enabled,
                last_synced_at = EXCLUDED.last_synced_at,
                last_status = EXCLUDED.last_status
            "#,
        )
        .bind(m.id)
        .bind(&m.name)
        .bind(&m.region)
        .bind(&m.base_url)
        .bind(&m.sync_mode)
        .bind(m.enabled)
        .bind(m.last_synced_at)
        .bind(&m.last_status)
        .bind(m.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_mirror(&self, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM mirrors WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn load_mirrors(&self) -> Result<Vec<MirrorRecord>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, name, region, base_url, sync_mode, enabled, last_synced_at, last_status, created_at FROM mirrors ORDER BY name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| MirrorRecord {
                id: r.get("id"),
                name: r.get("name"),
                region: r.get("region"),
                base_url: r.get("base_url"),
                sync_mode: r.get("sync_mode"),
                enabled: r.get("enabled"),
                last_synced_at: r.get("last_synced_at"),
                last_status: r.get("last_status"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    pub async fn load_audit_logs(&self) -> Result<Vec<AuditLogEntry>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, actor, action, resource_type, resource_id, created_at FROM audit_logs ORDER BY id ASC LIMIT 500",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| AuditLogEntry {
                id: r.get::<i64, _>("id").max(0) as u64,
                actor: r.get("actor"),
                action: r.get("action"),
                resource_type: r.get("resource_type"),
                resource_id: r.get("resource_id"),
                created_at: r.get::<DateTime<Utc>, _>("created_at"),
            })
            .collect())
    }

    pub async fn upsert_api_token(&self, rec: &ApiTokenRecord) -> Result<(), sqlx::Error> {
        let role_strs: Vec<String> = rec.roles.iter().map(|r| r.as_str().to_string()).collect();
        let user_row = sqlx::query(
            r#"
            INSERT INTO users (username, display_name, roles, auth_provider)
            VALUES ($1, $1, $2, 'api-token')
            ON CONFLICT (username) DO UPDATE SET username = EXCLUDED.username
            RETURNING id
            "#,
        )
        .bind(&rec.owner)
        .bind(&role_strs)
        .fetch_one(&self.pool)
        .await?;
        let user_id: Uuid = user_row.get("id");

        sqlx::query(
            r#"
            INSERT INTO api_tokens (id, user_id, name, token_hash, token_prefix, roles, owner_subject, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (id) DO UPDATE SET
                name = EXCLUDED.name,
                roles = EXCLUDED.roles,
                owner_subject = EXCLUDED.owner_subject
            "#,
        )
        .bind(rec.id)
        .bind(user_id)
        .bind(&rec.name)
        .bind(&rec.token_hash)
        .bind(&rec.token_prefix)
        .bind(&role_strs)
        .bind(&rec.owner)
        .bind(rec.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_api_token(&self, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM api_tokens WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn load_api_tokens(&self) -> Result<Vec<ApiTokenRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT t.id, t.name, COALESCE(t.owner_subject, u.username, 'admin') AS owner,
                   t.token_prefix, t.token_hash, t.roles, t.created_at
            FROM api_tokens t
            LEFT JOIN users u ON u.id = t.user_id
            ORDER BY t.created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let raw_roles: Vec<String> = r.get("roles");
                let mut roles: Vec<Role> = raw_roles.iter().map(|s| Role::parse_lossy(s)).collect();
                if roles.is_empty() {
                    roles.push(Role::Maintainer);
                }
                ApiTokenRecord {
                    id: r.get("id"),
                    name: r.get("name"),
                    owner: r.get("owner"),
                    token_prefix: r.get("token_prefix"),
                    token_hash: r.get("token_hash"),
                    roles,
                    created_at: r.get("created_at"),
                    is_bootstrap: false,
                }
            })
            .collect())
    }

    pub async fn insert_web_session(&self, rec: &WebSessionRecord) -> Result<(), sqlx::Error> {
        let role_strs: Vec<String> = rec.roles.iter().map(|r| r.as_str().to_string()).collect();
        sqlx::query(
            r#"
            INSERT INTO web_sessions
                (id, token_hash, subject, display_name, roles, auth_provider, source_token_id, created_at, expires_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(rec.id)
        .bind(&rec.token_hash)
        .bind(&rec.subject)
        .bind(&rec.display_name)
        .bind(&role_strs)
        .bind(&rec.auth_provider)
        .bind(rec.source_token_id)
        .bind(rec.created_at)
        .bind(rec.expires_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_web_session_by_hash(&self, token_hash: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM web_sessions WHERE token_hash = $1")
            .bind(token_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_web_sessions_by_token(&self, source_token_id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM web_sessions WHERE source_token_id = $1")
            .bind(source_token_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn prune_expired_web_sessions(&self) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM web_sessions WHERE expires_at <= now()")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn load_web_sessions(&self) -> Result<Vec<WebSessionRecord>, sqlx::Error> {
        let rows = sqlx::query(
            r#"
            SELECT id, token_hash, subject, display_name, roles, auth_provider,
                   source_token_id, created_at, expires_at
            FROM web_sessions
            WHERE expires_at > now()
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let raw_roles: Vec<String> = r.get("roles");
                let mut roles: Vec<Role> = raw_roles.iter().map(|s| Role::parse_lossy(s)).collect();
                if roles.is_empty() {
                    roles.push(Role::Viewer);
                }
                WebSessionRecord {
                    id: r.get("id"),
                    token_hash: r.get("token_hash"),
                    subject: r.get("subject"),
                    display_name: r.get("display_name"),
                    roles,
                    auth_provider: r.get("auth_provider"),
                    source_token_id: r.get("source_token_id"),
                    created_at: r.get("created_at"),
                    expires_at: r.get("expires_at"),
                }
            })
            .collect())
    }
}

fn parse_source_type(s: &str) -> SourceType {
    match s {
        "upload" => SourceType::Upload,
        "webhook" => SourceType::Webhook,
        "rebuild" => SourceType::Rebuild,
        _ => SourceType::Git,
    }
}

fn parse_build_state(s: &str) -> BuildState {
    match s {
        "preparing" => BuildState::Preparing,
        "env_building" => BuildState::EnvBuilding,
        "building" => BuildState::Building,
        "signing" => BuildState::Signing,
        "indexing" => BuildState::Indexing,
        "succeeded" => BuildState::Succeeded,
        "failed" => BuildState::Failed,
        "canceled" => BuildState::Canceled,
        _ => BuildState::Queued,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::state::{AppState, HubConfig};

    #[tokio::test]
    async fn postgres_full_entity_hydration_round_trip() {
        let url = std::env::var("BUILDIT_DATABASE_URL").unwrap_or_else(|_| {
            "postgres://buildit:buildit_dev_password@127.0.0.1:5432/buildit".into()
        });
        let Ok(db) = Db::connect(&url).await else {
            // Skip gracefully if no local PostgreSQL is running.
            return;
        };
        assert!(db.ping().await);

        let cfg = HubConfig {
            registry: "127.0.0.1:5000".into(),
            registry_insecure: false,
            data_dir: std::env::temp_dir().join(format!("buildit-db-test-{}", Uuid::new_v4())),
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
        };
        let state = AppState::bootstrap(PathBuf::from("../../profiles"), cfg, "bi_test".into(), Some(db.clone()));
        assert!(state.tags.read().await.is_empty());
        assert!(state.targets.read().await.is_empty());
        assert!(state.packages.read().await.is_empty());
        state.hydrate_from_db().await;

        let profiles = db.load_profiles().await.unwrap();
        assert!(!profiles.is_empty());
    }
}
