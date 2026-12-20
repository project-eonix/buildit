-- Generic per-package source preparation overrides and self-hosted VCS webhook API URLs.

ALTER TABLE packages
    ADD COLUMN IF NOT EXISTS source_prep_json JSONB NOT NULL DEFAULT '{}'::jsonb;

ALTER TABLE webhooks
    ADD COLUMN IF NOT EXISTS api_base_url TEXT;
