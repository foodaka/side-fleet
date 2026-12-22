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
3. From **Benchmarks > Replay last 10**, I pick a repo, up to 10 of my past tasks in it and 1 to 3
   models. Each task is replayed from where it started, and the batch page says how many of them each
   model would have shipped compared with the originals. **Use for new tasks** makes a model my
   default.
4. I can export redacted runs, human corrections, diffs, and review verdicts as JSONL
   (`trajectories` or `preferences` pairs) for external eval harnesses or fine-tuning pipelines.

## Data model

Migration `0050_benchmarks.sql`:

- `benchmarks`: `id`, `org_id`, `source_run_id`, `repo`, `task`, `title`, `reviewer` (JSONB, same
  shape as `runs.review`), `created_by`, `created_at`.
- `benchmark_runs`: `(benchmark_id, run_id)` primary key, `is_baseline` boolean, `position` int.

Migration `0051_benchmark_batches.sql` adds `benchmarks.batch_id`, and `benchmarks.stopped_at` for when
someone stops the batch. A batch is ordinary benchmarks
that share it, with the same candidates in the same positions and one judge. The runs a batch queues
(replays, their reviews, the reviews of the originals) carry the same `runs.batch_id`, and
`runs.blind` marks reviews whose reviewer wasn't told who did the work.

Each candidate run is a standard root `runs` row with:

- `isolation = 'worktree'`
- `forked_from = source_run_id`
- `fork_commit` set to the `before` snapshot commit of `source_run_id` (when running on the worker
  that holds that snapshot; otherwise starts from HEAD on an eligible worker)
- `review` set to the benchmark's reviewer setting so `review::after_finish` automatically queues a
  cross-model review when each candidate finishes

No worker changes are required.

## Fair judging

- One judge reviews every entry. Replaying a task also queues that judge's review of the original,
  unless it already gave a blind verdict. An ordinary review isn't reused, because that reviewer knew
  who did the work. The original isn't reviewed when it is archived, busy or was
  carried on with a follow-up message, or when the judge isn't available on its machine.
- The judge isn't told who did the work. It gets the task, the diff and the repo's checks. It doesn't
  get the author's conversation or earlier reviews, and it always starts a new session.
- It reads the diff between the entry's own `before` and `after` snapshots, not the branch, so a
  merged or moved branch doesn't change what it sees.
- The judge works in the author's worktree. It is told to leave the git log alone, but commit trailers
  or text the agent wrote into files can still give the author away.
- A review someone starts from the task's own page is an ordinary one. **Review baseline** on the
  benchmark page asks for a blind one (`blind: true` on `POST /v1/runs/{id}/review`).

## Batches

- **What can be replayed:** the caller's own finished tasks that were a single message, worked in
  their own worktree, changed files, and have a `before` snapshot. Plan mode, archived, forked and
  room tasks, tasks with attachments, and replays themselves don't count.
- **Before it starts:** every task's machine must have the models' agents and be able to run the judge,
  or the request is refused. A task made in "Ask me" mode is replayed and judged in `acceptEdits`,
  since nobody is watching to answer.
- **How the answer is counted:** only tasks with a blind verdict on both sides are compared
  (`paired`). A replay that failed to finish counts as not shipped, and its cost and time are left
  out. Stopped, unjudged or unfair ones are left out and the
  page says how many. The `outcome` is `running`, `too_few` (under 5 paired tasks), `holds_up` (shipped
  at least as many as the originals and at least half) or `falls_short`.
- **Staying out of the way:** queued batch work is claimed after everything else and doesn't count
  against the plan's active-run limit. The one exception is the review of an original that someone has
  since sent a message to: it goes first, so the message doesn't wait for the batch. Batch work stays out of the inbox (unless an approval is waiting), chat
  updates and the task list (unless running, pinned or carried on).
- **Side effects:** replays are told not to push, open pull requests or deploy. That is an
  instruction to the agent, not something Sidefleet enforces.

## HTTP API

All routes live under the developer router and respect org tenancy and API token scopes.

| Method & path | Scope | Description |
|---|---|---|
| `POST /v1/runs/{id}/replay` | `Tasks` | Create a benchmark from finished work run `{id}` and queue 1–6 candidate runs |
| `GET /v1/benchmarks` | `Read` | List benchmarks in the org (`?repo=&limit=`), newest first |
| `GET /v1/benchmarks/{id}` | `Read` | Full benchmark detail with baseline + candidate scorecards |
| `DELETE /v1/benchmarks/{id}` | `Tasks` | Delete a benchmark record (keeps underlying runs). 409 for a task in a batch |
| `GET /v1/benchmarks/replayable` | `Read` | The caller's past tasks that can be replayed fairly (`?repo=&limit=`), newest first |
| `POST /v1/benchmarks/batches` | `Tasks` | Replay 1–10 tasks on 1–3 targets: `{run_ids, targets, reviewer?}` (`reviewer` can't be `"off"`) |
| `GET /v1/benchmarks/batches/{id}` | `Read` | The batch: `judge`, `active`, one `standings` row per model, and its `benchmarks` |
| `POST /v1/benchmarks/batches/{id}/stop` | `Tasks` | Stop what is queued or running. Whoever started it, or an org owner |
| `DELETE /v1/benchmarks/batches/{id}` | `Tasks` | Stop and remove it, and archive replays nobody pinned or carried on. Same people |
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
- **Replay last 10 (`/benchmarks/batches/[id]`):** a tab in the New benchmark dialog starts one. Its
  page leads with one answer per model, then cost and time against the originals, then a
  task-by-task table. The Benchmarks list shows a batch as one card.
- **Mac app:** Matching `BenchmarkModels`, `BenchmarksAPI`, `BenchmarksStore`, `BenchmarksScreen`
  (list + scorecard + compare sheet + JSONL export), demo data in `DemoBenchmarks.swift`, and
  updated `macos/SPEC.md`.
