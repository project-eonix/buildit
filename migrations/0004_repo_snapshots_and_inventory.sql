-- Phase 4 schema extensions: env repo snapshots and installed package inventory.

ALTER TABLE env_images
    DROP CONSTRAINT IF EXISTS env_images_layer_kind_check;

ALTER TABLE env_images
    ADD CONSTRAINT env_images_layer_kind_check
    CHECK (layer_kind IN ('buildroot', 'base'));

ALTER TABLE env_images
    ADD COLUMN IF NOT EXISTS env_repo_snapshot_id TEXT,
    ADD COLUMN IF NOT EXISTS installed_packages_json JSONB NOT NULL DEFAULT '[]'::jsonb;

CREATE TABLE IF NOT EXISTS env_repo_snapshots (
    id TEXT PRIMARY KEY,
    base_snapshot_id TEXT NOT NULL,
    distro_profile_id TEXT NOT NULL,
    tag_name TEXT NOT NULL,
    arch TEXT NOT NULL,
    external_repos_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    internal_repos_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_env_repo_snapshots_lookup
    ON env_repo_snapshots (distro_profile_id, tag_name, arch, created_at DESC);

CREATE TABLE IF NOT EXISTS env_image_packages (
    env_key TEXT NOT NULL,
    name TEXT NOT NULL,
    epoch TEXT NOT NULL DEFAULT '',
    version TEXT NOT NULL,
    release TEXT NOT NULL DEFAULT '',
    arch TEXT NOT NULL DEFAULT '',
    checksum TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT 'external',
    PRIMARY KEY (env_key, name, epoch, version, release, arch)
);

CREATE INDEX IF NOT EXISTS idx_env_image_packages_name_ver
    ON env_image_packages (name, version, release, arch);
