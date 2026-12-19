//! Optional PostgreSQL persistence layer aligned with `migrations/0001_init.sql`.
//! Activated when `BUILDIT_DATABASE_URL` is configured.

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tracing::info;
use uuid::Uuid;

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
        info!("connected to PostgreSQL database");
        Ok(Self { pool })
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
        profile: &buildit_core::DistroProfile,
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

    pub async fn upsert_package(
        &self,
        id: Uuid,
        name: &str,
        description: &str,
        upstream_repo_url: &str,
        default_ref: &str,
        owner: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            INSERT INTO packages (id, name, description, upstream_repo_url, default_ref, owner)
            VALUES ($1, $2, $3, $4, $5, $6)
            ON CONFLICT (name) DO UPDATE SET
                description = EXCLUDED.description,
                upstream_repo_url = EXCLUDED.upstream_repo_url,
                default_ref = EXCLUDED.default_ref,
                owner = EXCLUDED.owner
            "#,
        )
        .bind(id)
        .bind(name)
        .bind(description)
        .bind(upstream_repo_url)
        .bind(default_ref)
        .bind(owner)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
