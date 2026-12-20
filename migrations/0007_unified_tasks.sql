-- Unified Koji-style task tracking for worker build tasks and hub-side
-- repository/maintenance workflows.

ALTER TABLE tasks
    ALTER COLUMN build_id DROP NOT NULL;

ALTER TABLE tasks
    DROP CONSTRAINT IF EXISTS tasks_kind_check;

ALTER TABLE tasks
    ADD CONSTRAINT tasks_kind_check CHECK (
        kind IN (
            'prep', 'env', 'build', 'sign', 'repo',
            'promote', 'merge_side_tag', 'repo_refresh',
            'mirror_sync', 'env_warm', 'env_gc', 'repro_verify'
        )
    );

ALTER TABLE tasks
    ADD COLUMN IF NOT EXISTS method TEXT NOT NULL DEFAULT 'buildArch',
    ADD COLUMN IF NOT EXISTS owner TEXT NOT NULL DEFAULT 'system',
    ADD COLUMN IF NOT EXISTS label TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS stage TEXT,
    ADD COLUMN IF NOT EXISTS started_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS finished_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_tasks_state_created
    ON tasks (state, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_tasks_parent
    ON tasks (parent_task_id);
CREATE INDEX IF NOT EXISTS idx_tasks_build
    ON tasks (build_id);

-- Allow standalone hub tasks (without a build_id) to store structured logs.
ALTER TABLE task_logs
    ALTER COLUMN build_id DROP NOT NULL;

CREATE INDEX IF NOT EXISTS idx_task_logs_task
    ON task_logs (task_id, id ASC);

-- Backfill finished_at for historical terminal build tasks when available.
UPDATE tasks t
SET finished_at = b.finished_at
FROM builds b
WHERE t.build_id = b.id
  AND t.finished_at IS NULL
  AND t.state IN ('succeeded', 'failed', 'canceled')
  AND b.finished_at IS NOT NULL;
