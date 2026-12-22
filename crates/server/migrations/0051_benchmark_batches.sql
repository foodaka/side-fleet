-- Replaying several past tasks at once: the benchmarks started together share a batch.
ALTER TABLE benchmarks ADD COLUMN batch_id uuid;
-- Set on all of a batch when someone stops it: nothing more is queued for it.
ALTER TABLE benchmarks ADD COLUMN stopped_at timestamptz;
CREATE INDEX benchmarks_batch_idx ON benchmarks (batch_id) WHERE batch_id IS NOT NULL;

-- The batch that queued a run: a replay, its review, or the judge's review of an original.
-- It stays after the batch is removed, so late finishes aren't taken for someone's own work.
ALTER TABLE runs ADD COLUMN batch_id uuid;
CREATE INDEX runs_batch_idx ON runs (batch_id) WHERE batch_id IS NOT NULL;

-- A review whose reviewer wasn't told who did the work. Only these count in a batch.
ALTER TABLE runs ADD COLUMN blind boolean NOT NULL DEFAULT false;
