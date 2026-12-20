-- Enhanced webhook rules: optional explicit package_name and separate push scratch policy.

ALTER TABLE webhooks
    ADD COLUMN IF NOT EXISTS package_name TEXT,
    ADD COLUMN IF NOT EXISTS scratch_on_push BOOLEAN NOT NULL DEFAULT true;
