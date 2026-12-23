-- Existing-balance budgeted benchmarks (PR 1).
-- Separate from approvals: budgets use their own confirmation, audit, and inbox flow.

CREATE TABLE budgets (
    id                      uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id                  uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    created_by              uuid REFERENCES users(id) ON DELETE SET NULL,
    worker_id               text NOT NULL,
    benchmark_id            uuid REFERENCES benchmarks(id) ON DELETE SET NULL,
    funding_mode            text NOT NULL DEFAULT 'existing_balance'
                            CHECK (funding_mode IN ('existing_balance')),
    cap_micros              bigint NOT NULL CHECK (cap_micros > 0),
    entry_cap_micros        bigint NOT NULL CHECK (entry_cap_micros > 0),
    entry_slots_total       int NOT NULL CHECK (entry_slots_total > 0),
    judge_cap_micros        bigint NOT NULL DEFAULT 0 CHECK (judge_cap_micros >= 0),
    judge_slots_total       int NOT NULL DEFAULT 0 CHECK (judge_slots_total >= 0),
    judge_slots_used        int NOT NULL DEFAULT 0
                            CHECK (judge_slots_used >= 0 AND judge_slots_used <= judge_slots_total),
    spent_micros            bigint NOT NULL DEFAULT 0 CHECK (spent_micros >= 0),
    openrouter_balance_micros bigint,
    status                  text NOT NULL DEFAULT 'preparing'
                            CHECK (status IN (
                                'preparing',
                                'insufficient_balance',
                                'awaiting_confirmation',
                                'ready',
                                'completed',
                                'exhausted',
                                'failed',
                                'cancelled',
                                'expired'
                            )),
    -- Prevents duplicate Prepare dispatches while a worker is actively checking balance/reserving.
    prepare_dispatched_at   timestamptz,
    -- Tracks last confirmed/terminal status delivered to the worker for local ledger sync.
    worker_synced_status    text,
    worker_sync_dispatched_at timestamptz,
    confirmed_by            uuid REFERENCES users(id) ON DELETE SET NULL,
    confirmed_at            timestamptz,
    -- Applies ONLY before status reaches 'ready' (never expires an already-ready budget or its queued runs).
    expires_at              timestamptz NOT NULL DEFAULT (now() + interval '1 hour'),
    error                   text,
    created_at              timestamptz NOT NULL DEFAULT now(),
    updated_at              timestamptz NOT NULL DEFAULT now(),
    CHECK ((entry_cap_micros * entry_slots_total) + (judge_cap_micros * judge_slots_total) <= cap_micros)
);

CREATE INDEX budgets_org_created_idx ON budgets (org_id, created_at DESC);
CREATE INDEX budgets_benchmark_idx ON budgets (benchmark_id) WHERE benchmark_id IS NOT NULL;
CREATE INDEX budgets_worker_pending_idx ON budgets (worker_id, status)
    WHERE status IN ('preparing', 'ready', 'completed', 'exhausted', 'failed', 'cancelled', 'expired');

-- Idempotent per-key billed spend ledger (survives retries, abnormal run endings, and run deletion).
-- NO ACTION on budget_id + org_id CASCADE avoids order-dependent failures during org deletion
-- while still blocking direct deletion of a budget that has spend records.
-- SET NULL on run_id ensures deleting a run never deletes spend rows or lowers recomputed spent_micros.
CREATE TABLE budget_key_spends (
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    budget_id       uuid NOT NULL REFERENCES budgets(id) ON DELETE NO ACTION,
    run_id          uuid REFERENCES runs(id) ON DELETE SET NULL,
    key_hash        text NOT NULL,
    key_name        text NOT NULL,
    limit_micros    bigint NOT NULL CHECK (limit_micros > 0),
    billed_micros   bigint NOT NULL DEFAULT 0 CHECK (billed_micros >= 0),
    revoked_at      timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (budget_id, key_hash)
);

CREATE INDEX budget_key_spends_run_idx ON budget_key_spends (run_id) WHERE run_id IS NOT NULL;

-- Link runs to a budget envelope. NO ACTION (checked at statement end, unlike RESTRICT) blocks
-- direct deletion of a referenced budget while keeping org cascade deletion order-independent.
ALTER TABLE runs ADD COLUMN budget_id uuid REFERENCES budgets(id) ON DELETE NO ACTION;
ALTER TABLE runs ADD COLUMN budget_cap_micros bigint CHECK (budget_cap_micros IS NULL OR budget_cap_micros > 0);
ALTER TABLE runs ADD CONSTRAINT runs_budget_cap_pair CHECK ((budget_id IS NULL) = (budget_cap_micros IS NULL));
CREATE INDEX runs_budget_idx ON runs (budget_id) WHERE budget_id IS NOT NULL;

-- Track cost provenance ('openrouter_key' | 'provider_reported' | 'model_priced').
ALTER TABLE run_usage ADD COLUMN cost_source text NOT NULL DEFAULT 'model_priced'
    CHECK (cost_source IN ('openrouter_key', 'provider_reported', 'model_priced'));

ALTER TABLE benchmarks ADD COLUMN IF NOT EXISTS judge_note text;
