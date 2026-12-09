-- Per-run, per-model token and cost usage (one row per model used in a run; e.g. a
-- Claude run that spawns a Haiku subagent records one row for Opus and one for Haiku).
CREATE TABLE run_usage (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id             uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    run_id             uuid NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    thread_id          uuid NOT NULL,
    agent              text NOT NULL,
    model              text NOT NULL,
    worker_id          text,
    repo               text NOT NULL DEFAULT '',
    created_by         uuid REFERENCES users(id) ON DELETE SET NULL,
    input_tokens       bigint NOT NULL DEFAULT 0,
    cache_read_tokens  bigint NOT NULL DEFAULT 0,
    cache_write_tokens bigint NOT NULL DEFAULT 0,
    output_tokens      bigint NOT NULL DEFAULT 0,
    reasoning_tokens   bigint NOT NULL DEFAULT 0,
    cost_usd           double precision,
    recorded_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, model)
);

CREATE INDEX run_usage_org_recorded_idx ON run_usage (org_id, recorded_at DESC);
CREATE INDEX run_usage_run_idx ON run_usage (run_id);

-- Per-org custom USD-per-1M-tokens price overrides (for unpriced, local, or custom models).
CREATE TABLE usage_price_overrides (
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    model         text NOT NULL,
    input_per_m   double precision NOT NULL,
    output_per_m  double precision NOT NULL,
    cache_read_m  double precision,
    cache_write_m double precision,
    updated_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, model)
);

-- Backfill existing finished runs that already recorded `usage` or `total_cost_usd` in `runs.result`.
WITH extracted AS (
    SELECT
        r.org_id,
        r.id AS run_id,
        COALESCE(r.parent_id, r.id) AS thread_id,
        r.agent,
        COALESCE(
            NULLIF(BTRIM(r.result->>'model'), ''),
            NULLIF(BTRIM(r.model), ''),
            r.agent
        ) AS model,
        r.worker_id,
        r.repo,
        r.created_by,
        CASE
            WHEN r.agent = 'codex' THEN GREATEST(
                0::bigint,
                COALESCE(NULLIF(r.result->'usage'->>'input', '')::bigint, 0)
                - COALESCE(NULLIF(r.result->'usage'->>'cache_read', '')::bigint, 0)
            )
            ELSE GREATEST(0::bigint, COALESCE(NULLIF(r.result->'usage'->>'input', '')::bigint, 0))
        END AS input_tokens,
        CASE
            WHEN r.agent = 'opencode' THEN GREATEST(0::bigint, COALESCE(
                NULLIF(r.result->'usage'->'cache'->>'read', '')::bigint,
                NULLIF(r.result->'usage'->>'cache_read', '')::bigint,
                0
            ))
            ELSE GREATEST(0::bigint, COALESCE(NULLIF(r.result->'usage'->>'cache_read', '')::bigint, 0))
        END AS cache_read_tokens,
        CASE
            WHEN r.agent = 'opencode' THEN GREATEST(0::bigint, COALESCE(
                NULLIF(r.result->'usage'->'cache'->>'write', '')::bigint,
                NULLIF(r.result->'usage'->>'cache_write', '')::bigint,
                0
            ))
            ELSE GREATEST(0::bigint, COALESCE(NULLIF(r.result->'usage'->>'cache_write', '')::bigint, 0))
        END AS cache_write_tokens,
        GREATEST(0::bigint, COALESCE(NULLIF(r.result->'usage'->>'output', '')::bigint, 0)) AS output_tokens,
        GREATEST(0::bigint, COALESCE(NULLIF(r.result->'usage'->>'reasoning', '')::bigint, 0)) AS reasoning_tokens,
        CASE
            WHEN jsonb_typeof(r.result->'total_cost_usd') = 'number'
                 AND (r.result->>'total_cost_usd')::double precision > 0
            THEN (r.result->>'total_cost_usd')::double precision
            ELSE NULL
        END AS cost_usd,
        COALESCE(r.finished_at, r.created_at) AS recorded_at
    FROM runs r
    WHERE r.result IS NOT NULL
      AND jsonb_typeof(r.result) = 'object'
      AND r.status IN ('succeeded', 'failed', 'stopped')
)
INSERT INTO run_usage (
    org_id, run_id, thread_id, agent, model, worker_id, repo, created_by,
    input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens,
    cost_usd, recorded_at
)
SELECT
    org_id, run_id, thread_id, agent, model, worker_id, repo, created_by,
    input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens,
    cost_usd, recorded_at
FROM extracted
WHERE input_tokens > 0
   OR cache_read_tokens > 0
   OR cache_write_tokens > 0
   OR output_tokens > 0
   OR reasoning_tokens > 0
   OR cost_usd IS NOT NULL
ON CONFLICT (run_id, model) DO NOTHING;
