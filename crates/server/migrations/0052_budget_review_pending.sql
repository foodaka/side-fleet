-- Track when a succeeded budgeted work run is between finish_run (Tx 1) and review::after_finish (Tx 2)
-- so concurrent run completions / late spend reports never prematurely complete the budget before
-- the automatic benchmark judge is queued.
ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS review_pending boolean NOT NULL DEFAULT false;
