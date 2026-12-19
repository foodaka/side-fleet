-- Model benchmarks (Replay & Compare): compare a finished work run against 1–6
-- replay runs started from the same `before` git snapshot, each reviewed automatically.
CREATE TABLE benchmarks (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    source_run_id uuid NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    repo          text NOT NULL,
    task          text NOT NULL,
    title         text,
    reviewer      jsonb,
    created_by    uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX benchmarks_org_created_idx ON benchmarks (org_id, created_at DESC);
CREATE INDEX benchmarks_source_run_idx ON benchmarks (source_run_id);

CREATE TABLE benchmark_runs (
    benchmark_id uuid NOT NULL REFERENCES benchmarks(id) ON DELETE CASCADE,
    run_id       uuid NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    is_baseline  boolean NOT NULL DEFAULT false,
    position     integer NOT NULL DEFAULT 0,
    PRIMARY KEY (benchmark_id, run_id)
);

CREATE INDEX benchmark_runs_run_idx ON benchmark_runs (run_id);
