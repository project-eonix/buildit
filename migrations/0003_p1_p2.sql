-- Phase 2 (P1) and Phase 3 (P2) schema extensions for buildit-hub.

ALTER TABLE tags
    ADD COLUMN IF NOT EXISTS is_side_tag BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS base_tag TEXT,
    ADD COLUMN IF NOT EXISTS merged_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS archived BOOLEAN NOT NULL DEFAULT false;

ALTER TABLE builds
    ADD COLUMN IF NOT EXISTS tags TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    ADD COLUMN IF NOT EXISTS base_cache_hit BOOLEAN,
    ADD COLUMN IF NOT EXISTS repo_index_sha256 TEXT,
    ADD COLUMN IF NOT EXISTS artifacts_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    ADD COLUMN IF NOT EXISTS base_dockerfile TEXT,
    ADD COLUMN IF NOT EXISTS buildroot_dockerfile TEXT,
    ADD COLUMN IF NOT EXISTS compile_cache_mode TEXT NOT NULL DEFAULT 'strict';

ALTER TABLE tasks
    ADD COLUMN IF NOT EXISTS extra_deps TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[];

ALTER TABLE webhooks
    ADD COLUMN IF NOT EXISTS target_name TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS secret_plain TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS status_token TEXT;

CREATE TABLE IF NOT EXISTS chain_builds (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL,
    target_name TEXT NOT NULL,
    state TEXT NOT NULL,
    continue_on_error BOOLEAN NOT NULL DEFAULT false,
    nodes_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_by TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS mass_rebuilds (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL,
    target_name TEXT NOT NULL,
    side_tag TEXT,
    state TEXT NOT NULL,
    waves_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_by TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS repro_reports (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    build_id UUID NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    rebuild_id UUID REFERENCES builds(id) ON DELETE SET NULL,
    reproducible BOOLEAN NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    artifact_diffs_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    diffoscope_output TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS mirrors (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL UNIQUE,
    region TEXT NOT NULL,
    base_url TEXT NOT NULL,
    sync_mode TEXT NOT NULL DEFAULT 'pull',
    enabled BOOLEAN NOT NULL DEFAULT true,
    last_synced_at TIMESTAMPTZ,
    last_status TEXT NOT NULL DEFAULT 'pending',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
