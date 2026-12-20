-- Allow hub-originated build logs (without a specific task_id) to persist in task_logs.
ALTER TABLE task_logs
    ALTER COLUMN task_id DROP NOT NULL;
