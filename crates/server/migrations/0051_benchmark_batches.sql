-- Replaying several past tasks at once: the benchmarks started together share a batch.
ALTER TABLE benchmarks ADD COLUMN batch_id uuid;
CREATE INDEX benchmarks_batch_idx ON benchmarks (batch_id) WHERE batch_id IS NOT NULL;
