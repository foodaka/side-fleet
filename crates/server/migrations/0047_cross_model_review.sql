-- A review run reviews the work run it names; the thread's review setting lives on its root.
ALTER TABLE runs ADD COLUMN review_of uuid REFERENCES runs(id) ON DELETE CASCADE;
ALTER TABLE runs ADD COLUMN review jsonb;   -- on root runs: null = off, {"agent": null|"codex", "model": "", "effort": null}
ALTER TABLE runs ADD COLUMN verdict jsonb;  -- on review runs, once finished
CREATE INDEX runs_review_of ON runs (review_of) WHERE review_of IS NOT NULL;
CREATE INDEX run_events_review_skipped ON run_events (run_id) WHERE kind = 'review_skipped';

CREATE TABLE project_settings (
    org_id     uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    repo       text NOT NULL,
    review     jsonb,          -- null = off; same shape as runs.review
    pairing    jsonb,          -- {"claude": "codex", ...}; null = the default pairing
    updated_by uuid REFERENCES users(id) ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, repo)
);
