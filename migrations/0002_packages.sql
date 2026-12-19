-- First-class Package entity and Koji-style tag package allowlist/ownership.

CREATE TABLE IF NOT EXISTS packages (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    upstream_repo_url TEXT NOT NULL DEFAULT '',
    default_ref TEXT NOT NULL DEFAULT 'main',
    owner TEXT NOT NULL DEFAULT 'admin',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS tag_packages (
    tag_id UUID NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    package_id UUID NOT NULL REFERENCES packages(id) ON DELETE CASCADE,
    owner TEXT NOT NULL DEFAULT 'admin',
    blocked BOOLEAN NOT NULL DEFAULT false,
    added_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tag_id, package_id)
);

ALTER TABLE builds
    ADD COLUMN IF NOT EXISTS package_id UUID REFERENCES packages(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS idx_builds_package_id ON builds (package_id, created_at DESC);
