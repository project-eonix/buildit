-- buildit initial PostgreSQL schema (Stage 1)
CREATE EXTENSION IF NOT EXISTS "pgcrypto";

CREATE TABLE IF NOT EXISTS users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    password_hash TEXT,
    roles TEXT[] NOT NULL DEFAULT ARRAY['viewer'],
    auth_provider TEXT NOT NULL DEFAULT 'local',
    external_subject TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS api_tokens (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    token_prefix TEXT NOT NULL,
    roles TEXT[] NOT NULL DEFAULT ARRAY['maintainer'],
    last_used_at TIMESTAMPTZ,
    expires_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS signing_keys (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL UNIQUE,
    algo TEXT NOT NULL CHECK (algo IN ('gpg-rpm', 'abuild-rsa', 'none')),
    fingerprint TEXT NOT NULL,
    public_key_pem TEXT NOT NULL,
    key_ref TEXT NOT NULL, -- reference only; private key NEVER stored in DB
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS distro_profiles (
    id TEXT PRIMARY KEY, -- e.g. "fedora-44", "alpine-3.24"
    distro_id TEXT NOT NULL,
    version TEXT NOT NULL,
    family TEXT NOT NULL CHECK (family IN ('rpm', 'apk', 'custom')),
    display_name TEXT NOT NULL,
    buildroot_mode TEXT NOT NULL CHECK (buildroot_mode IN ('repo-scratch', 'base-image')),
    arches TEXT[] NOT NULL,
    profile_yaml TEXT NOT NULL,
    default_signing_key_id UUID REFERENCES signing_keys(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS tags (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL UNIQUE,
    distro_profile_id TEXT NOT NULL REFERENCES distro_profiles(id) ON DELETE CASCADE,
    locked BOOLEAN NOT NULL DEFAULT false,
    description TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS tag_inheritances (
    child_tag_id UUID NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    parent_tag_id UUID NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    priority INTEGER NOT NULL DEFAULT 100,
    PRIMARY KEY (child_tag_id, parent_tag_id),
    CHECK (child_tag_id <> parent_tag_id)
);

CREATE TABLE IF NOT EXISTS targets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL UNIQUE,
    distro_profile_id TEXT NOT NULL REFERENCES distro_profiles(id) ON DELETE CASCADE,
    build_tag_id UUID NOT NULL REFERENCES tags(id),
    dest_tag_id UUID NOT NULL REFERENCES tags(id),
    enabled_arches TEXT[] NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS repo_snapshots (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tag_id UUID NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    arch TEXT NOT NULL,
    generation BIGINT NOT NULL,
    s3_prefix TEXT NOT NULL,
    index_sha256 TEXT,
    state TEXT NOT NULL CHECK (state IN ('building', 'ready', 'expired', 'failed')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (tag_id, arch, generation)
);

CREATE TABLE IF NOT EXISTS env_images (
    env_key TEXT PRIMARY KEY,
    layer_kind TEXT NOT NULL CHECK (layer_kind IN ('l1-env', 'l2-base')),
    parent_env_key TEXT REFERENCES env_images(env_key) ON DELETE SET NULL,
    distro_profile_id TEXT NOT NULL REFERENCES distro_profiles(id) ON DELETE CASCADE,
    arch TEXT NOT NULL,
    buildroot_mode TEXT NOT NULL CHECK (buildroot_mode IN ('repo-scratch', 'base-image')),
    repo_snapshot_id UUID REFERENCES repo_snapshots(id) ON DELETE SET NULL,
    oci_ref TEXT NOT NULL,
    oci_digest TEXT,
    deps_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    hit_count BIGINT NOT NULL DEFAULT 0,
    pinned BOOLEAN NOT NULL DEFAULT false,
    last_used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_env_images_lookup ON env_images (distro_profile_id, arch, layer_kind);
CREATE INDEX IF NOT EXISTS idx_env_images_gc ON env_images (pinned, last_used_at);

CREATE TABLE IF NOT EXISTS workers (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL UNIQUE,
    arch TEXT NOT NULL,
    runtime_kind TEXT NOT NULL CHECK (runtime_kind IN ('docker', 'kubernetes')),
    labels JSONB NOT NULL DEFAULT '{}'::jsonb,
    concurrency INTEGER NOT NULL DEFAULT 1,
    active_tasks INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'online' CHECK (status IN ('online', 'draining', 'offline')),
    last_heartbeat_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS builds (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    target_id UUID NOT NULL REFERENCES targets(id),
    distro_profile_id TEXT NOT NULL REFERENCES distro_profiles(id),
    package_name TEXT NOT NULL,
    nvr TEXT NOT NULL,
    is_scratch BOOLEAN NOT NULL DEFAULT false,
    source_type TEXT NOT NULL CHECK (source_type IN ('git', 'upload', 'webhook', 'rebuild')),
    source_uri TEXT NOT NULL,
    source_ref TEXT NOT NULL DEFAULT '',
    source_commit TEXT,
    source_sha256 TEXT,
    arches TEXT[] NOT NULL,
    repo_snapshot_id UUID REFERENCES repo_snapshots(id) ON DELETE SET NULL,
    env_key TEXT REFERENCES env_images(env_key) ON DELETE SET NULL,
    env_cache_hit BOOLEAN,
    state TEXT NOT NULL CHECK (state IN (
        'queued', 'preparing', 'env_building', 'building',
        'signing', 'indexing', 'succeeded', 'failed', 'canceled'
    )),
    error_summary TEXT,
    manifest_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_by TEXT NOT NULL,
    started_at TIMESTAMPTZ,
    finished_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Enforce immutable formal NVR once succeeded (scratch builds exempted)
CREATE UNIQUE INDEX IF NOT EXISTS idx_builds_formal_nvr_unique
    ON builds (distro_profile_id, nvr)
    WHERE is_scratch = false AND state = 'succeeded';

CREATE INDEX IF NOT EXISTS idx_builds_state ON builds (state, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_builds_distro ON builds (distro_profile_id, created_at DESC);

CREATE TABLE IF NOT EXISTS tasks (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    build_id UUID NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    parent_task_id UUID REFERENCES tasks(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('prep', 'env', 'build', 'sign', 'repo')),
    arch TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('queued', 'leased', 'running', 'succeeded', 'failed', 'canceled')),
    priority INTEGER NOT NULL DEFAULT 100,
    assigned_worker_id UUID REFERENCES workers(id) ON DELETE SET NULL,
    lease_expires_at TIMESTAMPTZ,
    retry_count INTEGER NOT NULL DEFAULT 0,
    max_retries INTEGER NOT NULL DEFAULT 2,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    result_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    error_message TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_tasks_queue ON tasks (state, arch, priority DESC, created_at ASC);

CREATE TABLE IF NOT EXISTS task_logs (
    id BIGSERIAL PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    build_id UUID NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    stage TEXT NOT NULL,
    stream TEXT NOT NULL CHECK (stream IN ('stdout', 'stderr', 'system')),
    line TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_task_logs_build ON task_logs (build_id, id ASC);

CREATE TABLE IF NOT EXISTS build_artifacts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    build_id UUID NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    arch TEXT NOT NULL,
    filename TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('pkg', 'src', 'debug', 'log', 'manifest')),
    s3_key TEXT NOT NULL,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    sha256 TEXT NOT NULL,
    signing_key_id UUID REFERENCES signing_keys(id) ON DELETE SET NULL,
    signed BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS tag_builds (
    tag_id UUID NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    build_id UUID NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    tagged_by TEXT NOT NULL,
    tagged_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tag_id, build_id)
);

CREATE TABLE IF NOT EXISTS webhooks (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL,
    provider TEXT NOT NULL CHECK (provider IN ('github', 'gitlab', 'gitea')),
    repo_url TEXT NOT NULL,
    branch_pattern TEXT NOT NULL DEFAULT '*',
    target_id UUID NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    secret_hash TEXT NOT NULL,
    scratch_on_pr BOOLEAN NOT NULL DEFAULT true,
    enabled BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS audit_logs (
    id BIGSERIAL PRIMARY KEY,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    resource_type TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    details_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
