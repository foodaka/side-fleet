# Model benchmarks (Replay & Compare) and trajectory export

Status: MVP spec.

## Why

Teams running coding agents across frontier models (Claude, Codex, Antigravity) and open-weight
models (Qwen, DeepSeek, Kimi, GLM, local Ollama via `opencode`) have no reliable way to answer two
questions on their own codebases:

1. Which tasks can safely move from a rented frontier model to a cheaper or self-hosted open-weight
   model without losing quality?
2. When a new model drops, does it actually perform better on our repos than what we use today?

Sidefleet already captures everything needed to answer both: every run keeps a `before` git
snapshot, runs in an isolated worktree, tracks token and USD usage in `run_usage`, and supports
cross-model review with structured verdicts (`ship`, `fix`, `start_over`) and repo checks.

## User stories

1. On any finished task, I click **Compare models**, pick 1 to 6 `(agent, model)` targets and a
   reviewer, and start a benchmark. Each candidate starts from the original task's `before`
   snapshot in its own worktree, runs the same prompt, and is reviewed automatically when it
   finishes.
2. On the **Benchmarks** page (and a benchmark's detail view), I see the original run and every
   candidate side by side: review verdict, checks passed, estimated USD cost, tokens, duration,
   diff stats, and a link to each thread's diff.
3. I can export redacted runs, human corrections, diffs, and review verdicts as JSONL
   (`trajectories` or `preferences` pairs) for external eval harnesses or fine-tuning pipelines.

## Data model

Migration `0050_benchmarks.sql`:

- `benchmarks`: `id`, `org_id`, `source_run_id`, `repo`, `task`, `title`, `reviewer` (JSONB, same
  shape as `runs.review`), `created_by`, `created_at`.
- `benchmark_runs`: `(benchmark_id, run_id)` primary key, `is_baseline` boolean, `position` int.

Each candidate run is a standard root `runs` row with:

- `isolation = 'worktree'`
- `forked_from = source_run_id`
- `fork_commit` set to the `before` snapshot commit of `source_run_id` (when running on the worker
  that holds that snapshot; otherwise starts from HEAD on an eligible worker)
- `review` set to the benchmark's reviewer setting so `review::after_finish` automatically queues a
  cross-model review when each candidate finishes

No worker changes are required.

## HTTP API

All routes live under the developer router and respect org tenancy and API token scopes.

| Method & path | Scope | Description |
|---|---|---|
| `POST /v1/runs/{id}/replay` | `Tasks` | Create a benchmark from finished work run `{id}` and queue 1–6 candidate runs |
| `GET /v1/benchmarks` | `Read` | List benchmarks in the org (`?repo=&limit=`), newest first |
| `GET /v1/benchmarks/{id}` | `Read` | Full benchmark detail with baseline + candidate scorecards |
| `DELETE /v1/benchmarks/{id}` | `Tasks` | Delete a benchmark record (keeps underlying runs) |
| `GET /v1/export/trajectories` | `Read` | Stream redacted JSONL (`?repo=&benchmark_id=&run_id=&verdict=&format=trajectories\|preferences&limit=`) |

### `POST /v1/runs/{id}/replay`

Request body:

```json
{
  "targets": [
    { "agent": "opencode", "model": "openrouter/qwen/qwen3-coder", "effort": null },
    { "agent": "codex", "model": "", "effort": "medium" }
  ],
  "reviewer": "auto",
  "worker_id": null
}
```

Validation:

- `id` must exist in the caller's org, be a work run (`kind = 'agent'`, `review_of IS NULL`), and
  have a terminal status (`succeeded`, `failed`, or `stopped`).
- `targets` must contain 1 to 6 entries with valid `agent`, `model`, and `effort`.
- `reviewer` defaults to `"auto"` and is parsed with `review::parse_setting`.
- If the source run uses `bypassPermissions`, API tokens require `Full` scope.

Returns `201 Created` with `BenchmarkDetail`.

### `BenchmarkDetail`

Each entry in `entries` (baseline first, then candidates in `position` order) includes:

- `run_id`, `is_baseline`, `position`, `agent`, `model`, `effort`, `status`
- `created_at`, `started_at`, `finished_at`, `duration_ms`
- `review_run_id`, `review_status`, `review_agent`, `review_model`, `verdict`
- `input_tokens`, `output_tokens`, `cache_read_tokens`, `cache_write_tokens`, `reasoning_tokens`,
  `cost_usd`
- `diff_files`, `diff_added`, `diff_removed`
- `used_snapshot` (true when `fork_commit` was set, or on the baseline)

### `GET /v1/export/trajectories`

Returns `application/x-ndjson` with `Content-Disposition: attachment`.

- `format=trajectories` (default): one `sidefleet.trajectory.v1` JSON object per finished work
  thread, containing redacted task, turns (user/assistant text + tool call summaries), final diff,
  latest review verdict, token/cost usage, and duration.
- `format=preferences`: one `sidefleet.preference.v1` JSON object per `(chosen, rejected)` pair
  derived from benchmarks where one entry got `ship` (or `succeeded`) and another got
  `fix`/`start_over` (or `failed`).

## UI (Web + Mac)

- **Thread page:** Add a **Compare models** action on finished work threads that opens a dialog to
  pick 1–6 `(agent, model)` targets and a reviewer, then navigates to the benchmark scorecard.
- **Benchmarks page (`/benchmarks` and `/benchmarks/[id]`):** Listed in the sidebar alongside
  Usage. Shows recent benchmarks with pass/cost summary, a live side-by-side scorecard table
  (status, verdict, checks, cost, duration, diff stats, open thread), and a **Download JSONL**
  export action (`Trajectories` / `Preferences`).
- **Mac app:** Matching `BenchmarkModels`, `BenchmarksAPI`, `BenchmarksStore`, `BenchmarksScreen`
  (list + scorecard + compare sheet + JSONL export), demo data in `DemoBenchmarks.swift`, and
  updated `macos/SPEC.md`.
