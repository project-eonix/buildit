-- Web UI HttpOnly session persistence and API token owner subject tracking
ALTER TABLE api_tokens
    ADD COLUMN IF NOT EXISTS owner_subject TEXT;

CREATE TABLE IF NOT EXISTS web_sessions (
    id UUID PRIMARY KEY,
    token_hash TEXT NOT NULL UNIQUE,
    subject TEXT NOT NULL,
    display_name TEXT NOT NULL,
    roles TEXT[] NOT NULL DEFAULT ARRAY['viewer'],
    auth_provider TEXT NOT NULL DEFAULT 'api-token',
    source_token_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_web_sessions_expires
    ON web_sessions (expires_at);

CREATE INDEX IF NOT EXISTS idx_web_sessions_source_token
    ON web_sessions (source_token_id)
    WHERE source_token_id IS NOT NULL;
