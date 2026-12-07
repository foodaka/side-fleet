# Cross-model review: server implementation notes

## What was built

- `docs/specs/cross-model-review.md`: spec kept in line with the server behaviour and review fixes.
- `crates/server/migrations/0047_cross_model_review.sql`: adds `review_of`, `review`, `verdict`, `runs_review_of` index, `run_events_review_skipped` partial index, and `project_settings`.
- `crates/core/src/models.rs`:
  - `Run`: `review_of: Option<Uuid>`, `review: Option<Value>`, `verdict: Option<Value>`.
  - `RunSummary`: `review: Option<Value>`.
  - `CreateRunRequest`: `review: Option<Value>`.
  - Added `SetReviewRequest`, `StartReviewRequest`, `ProjectSettings`, `SetProjectSettingsRequest`.
- `crates/server/src/review.rs` (registered in `crates/server/src/lib.rs`):
  - Constants `MAX_AUTO_REVIEWS = 3`, `MAX_REVIEWS = 6`.
  - Pure functions + unit tests: `parse_setting`, `parse_pairing`, `default_pairing`, `paired_reviewer`, `is_agent_signed_out`, `available_agents`, `pick_reviewer`, `effective_permission_mode`, `work_messages`, `prompt`, `parse_verdict` (including unclosed final JSON blocks).
  - DB + orchestration: `project_setting`, `runnable_reviewers` (excludes signed-out, `signed_in: false`, usage-limited, and suspended agents), `start_review_tx`, `after_finish` (locks root row, skips archived threads, records `review_skipped` for `no_other_agent`, `cap`, and `failed_to_start`).
- `crates/server/src/db.rs`:
  - Extended `RUN_COLS`, `row_to_run`, `NewRun`/`create_run`, `NewFork`/`create_fork` (inherits project setting), `set_review`.
  - `session_for` skips `review_of` runs so work agents keep their sessions across reviews.
  - `create_follow_up` / `create_follow_up_tx`: replies inherit agent, model, effort, permission mode, and failover from the latest work run (`kind = 'agent' AND review_of IS NULL`); review runs force `failover = false` and never clear `archived_at` / `snoozed_until`.
  - `create_pr_run` filters out `review_of` runs from `PrRequest.messages`; `thread_digest` omits review prompts; `move_lost_run` refuses review runs.
  - `list_runs` populates `RunSummary.review` using a post-`LIMIT` indexed query for `review_skipped`.
  - `finish_run` parses/stores `runs.verdict` and appends `review_verdict` before `status: succeeded`; signed-out review runs finish as `failed` instead of requeueing.
- `crates/server/src/fork.rs`: review runs in handoff transcripts are labelled `## Review by <Agent>` without the review prompt.
- `crates/server/src/projects.rs`: `GET /v1/project-settings` and `PUT /v1/project-settings`.
- `crates/server/src/routes.rs`:
  - `start_run` and `fork_run` resolve project review settings; `follow_up` inherits full-access check from the latest work run.
  - `PUT /v1/runs/{id}/review` (with `check_full_access` unless setting is off) and `POST /v1/runs/{id}/review` (locks root row, uses `runnable_reviewers`, uses room branch only when `integrated_at` is set).
  - `finish_run` calls `review::after_finish` before publishing work run events and skips `chat_updates::run_finished` when a review is queued.
  - `stop_run` triggers `chat_updates::run_finished` when a review run is stopped directly.
  - `run_events_sse` drains trailing events (`events_since(next_seq)`) before sending `end` so live pages receive `review_skipped`.
- `crates/server/src/auth.rs`: added `/v1/project-settings` (`GET`: `read`, `PUT`: `tasks`) and `/v1/runs/{id}/review` (`PUT`/`POST`: `tasks`).
- `crates/server/src/attention.rs` & `crates/server/src/inbox.rs`: `Reason::ReviewShip`, `Reason::ReviewFix`, `Reason::ReviewStartOver`.
- `crates/server/src/chat_updates.rs`: verdict-specific next steps on `reviewed_text`; stopped/failed reviews send `task.finished` with `review_failed_text`.
- `crates/server/tests/api.rs`: 11 cross-model review integration tests covering the full spec plus push/chat ordering, failure/stop/unknown inbox handling, reply inheritance and session preservation, PR/fork/archive/snooze, failover/sign-out/limit/suspension, `MAX_REVIEWS`, teammate 403, token full-access 403, and live SSE `review_skipped`.
- `docs/API.md`: documented endpoints, scopes, inbox reasons, and the "Cross-model review" section.

## Exact JSON shapes

### `Run` new fields (`GET /v1/runs/:id`, `GET /v1/runs/:id/thread`, `PUT /v1/runs/:id/review`)

- `review_of`: `Uuid | null`
- `review`: omitted when off (`None`), `{"agent": null}` for auto, or `{"agent": "codex", "model": "", "effort": null}` for a specific reviewer.
  - `Run.review` uses `skip_serializing_if = "Option::is_none"` because `RunSummary` flattens `Run` (`#[serde(flatten)]`) and defines its own `review` field; skipping `None` prevents duplicate `"review"` keys in `RunSummary` JSON.
- `verdict`: `null` or:
  ```json
  {
    "verdict": "ship" | "fix" | "start_over" | "unknown",
    "summary": "one or two sentences",
    "reasons": ["short reason"],
    "checks": [{"name": "cargo test", "ok": true, "note": "212 passed"}]
  }
  ```

### `RunSummary.review` (`GET /v1/runs`)

- `null` when there is no review run, no `review_skipped` event, and the thread's review setting is off.
- Otherwise:
  ```json
  {
    "setting": null | {"agent": null} | {"agent": "codex", "model": "", "effort": null},
    "state": null | "queued" | "running" | "done" | "failed" | "skipped",
    "agent": null | "claude" | "codex" | "opencode" | "antigravity",
    "verdict": null | {
      "verdict": "ship" | "fix" | "start_over" | "unknown",
      "summary": "...",
      "reasons": ["..."],
      "checks": [{"name": "...", "ok": true, "note": "..."}]
    },
    "review_of": null | "<uuid>",
    "stale": false | true
  }
  ```

### `POST /v1/runs`

Optional field `review`: omitted/`null` inherits project setting (default off), `"off"` overrides project setting to off, `"auto"`/`{"agent": null}`, or `{"agent": "codex", "model"?: "", "effort"?: null}`.

### `PUT /v1/runs/:id/review`

- Request: `{"review": "off" | "auto" | null | {"agent": null} | {"agent": "codex", "model"?: "", "effort"?: null}}`
- Response (`200 OK`): the thread's root `Run`.

### `POST /v1/runs/:id/review`

- Request (optional body, empty or `{}` allowed): `{"agent"?: "codex", "model"?: "", "effort"?: null}`
- Response (`202 Accepted`): `{"id": "<uuid>", "status": "queued"}`.
- Errors: `409` if running, latest work run didn't succeed, or 6 reviews already exist; `400` if the named agent is the work agent or unavailable (missing, signed out, at usage limit, or suspended), or no other agent is available.

### `GET /v1/project-settings` and `PUT /v1/project-settings`

- `GET` (`200 OK`): `[{"repo": "...", "review": null | {...}, "pairing": null | {"claude": "codex"}, "updated_at": "..."}]`
- `PUT` request: `{"repo": "...", "review": "off" | "auto" | {...}, "pairing"?: {"claude": "codex"} | null}`
- `PUT` (`200 OK`): full `Vec<ProjectSettings>` for the org, matching `PUT /v1/project-icons`.

### Run events

- `review_started` (on review run, when falling back): `{"agent": "antigravity", "wanted": "codex", "fell_back": true, "machine": "move37"}`
- `review_verdict` (on review run, on succeed): `{"verdict": "ship", "summary": "...", "reasons": [...], "checks": [...], "review_of": "<uuid>", "agent": "codex"}`
- `review_skipped` (on work run): `{"reason": "no_other_agent" | "cap" | "failed_to_start", "wanted": "codex", "machine": "move37", "message": "..."}`

### Inbox reasons

- `review_ship`: `"Reviewed: ready to ship"`
- `review_fix`: `"Reviewed: needs fixes"`
- `review_start_over`: `"Reviewed: start over"`

## Notes for integration

- `RunSummary.review.verdict` is the full verdict object (`{verdict, summary, reasons, checks}` or `null`).
- `Run.review` is omitted when off so `RunSummary`'s `#[serde(flatten)]` emits a single `"review"` key.
- `review_started` includes `machine` and `review_skipped` includes `message`.
- `db::finish_run` commits before `review::after_finish` locks the root row and queues the review (avoiding lock-order deadlocks on child->root locks); `after_finish` still runs before the work run's events are published so inbox/push/chat never fire for a reviewed work run.
- RunSummary.review carries review_of and stale (see list_runs).
