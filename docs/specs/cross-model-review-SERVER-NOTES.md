# Cross-model review: server implementation notes

## What was built

- `docs/specs/cross-model-review.md`: saved verbatim from the spec.
- `crates/server/migrations/0047_cross_model_review.sql`: adds `review_of`, `review`, `verdict` and the `runs_review_of` index on `runs`, plus the `project_settings` table.
- `crates/core/src/models.rs`:
  - `Run`: added `review_of: Option<Uuid>`, `review: Option<Value>`, `verdict: Option<Value>`.
  - `RunSummary`: added `review: Option<Value>`.
  - `CreateRunRequest`: added `review: Option<Value>`.
  - Added `SetReviewRequest`, `StartReviewRequest`, `ProjectSettings`, `SetProjectSettingsRequest`.
- `crates/server/src/review.rs` (registered in `crates/server/src/lib.rs`):
  - Constants `MAX_AUTO_REVIEWS = 3` and `MAX_REVIEWS = 6`.
  - Pure functions with unit tests: `parse_setting`, `parse_pairing`, `default_pairing`, `paired_reviewer`, `available_agents`, `pick_reviewer`, `effective_permission_mode`, `prompt`, `parse_verdict`.
  - Orchestration: `project_setting`, `start_review` (shared by auto and manual review), `after_finish`, and `review_started` / `review_skipped` event recording.
- `crates/server/src/db.rs`:
  - Extended `RUN_COLS` and `row_to_run` with `review_of`, `review`, `verdict`.
  - Extended `NewRun` / `create_run` to persist `review`, added `set_review`, extended `create_follow_up` with `review_of: Option<Uuid>`, made `default_model` and `worker_has_agent` `pub`.
  - Extended `list_runs` to populate `RunSummary.review` from the root setting, latest review run, and latest `review_skipped` event.
  - Extended `finish_run` to parse and store `runs.verdict` and append the `review_verdict` event (before `status: succeeded`, so SSE clients and `inbox::watch` see the verdict atomically) when a review run succeeds.
- `crates/server/src/projects.rs`: added `GET /v1/project-settings` and `PUT /v1/project-settings` next to `/v1/project-icons`.
- `crates/server/src/routes.rs`:
  - `start_run` resolves `review` (request > project setting > off).
  - Registered and implemented `PUT /v1/runs/{id}/review` and `POST /v1/runs/{id}/review`.
  - `finish_run` calls `review::after_finish` before publishing the work run's events, publishes any `review_skipped` event after them, and skips `chat_updates::run_finished` when a review was queued.
- `crates/server/src/auth.rs`: added `/v1/project-settings` (`GET`: `read`, `PUT`: `tasks`) and `/v1/runs/{id}/review` (`PUT`/`POST`: `tasks`) to API token scopes and tests.
- `crates/server/src/attention.rs` & `crates/server/src/inbox.rs`: added `Reason::ReviewShip`, `Reason::ReviewFix`, `Reason::ReviewStartOver` with labels and unit tests; inbox reads `is_review` and `verdict->>'verdict'` for the latest run.
- `crates/server/src/chat_updates.rs`: review runs that finish send `task.finished` with the verdict label, summary and findings in the text (or note that the review didn't finish if it failed).
- `crates/server/tests/api.rs`: added 6 integration tests covering all scenarios from the spec's Tests section.
- `docs/API.md`: documented the new endpoints, scopes, inbox reasons, and added the "Cross-model review" section.

## Exact JSON shapes

### `Run` new fields (`GET /v1/runs/:id`, `GET /v1/runs/:id/thread`, `PUT /v1/runs/:id/review`)

- `review_of`: `Uuid | null` (present on every run; `null` on work runs, the work run's UUID on review runs).
- `review`: omitted when off (`None`), `{"agent": null}` for auto, or `{"agent": "codex", "model": "", "effort": null}` for a specific reviewer.
  - Note: `Run.review` uses `skip_serializing_if = "Option::is_none"` because `RunSummary` flattens `Run` (`#[serde(flatten)]`) and defines its own `review` field; without skipping `None` on `Run.review`, `RunSummary` would emit duplicate `"review"` keys in JSON.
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
    }
  }
  ```
  `state` is `null` when the thread has review enabled (`setting` is non-null) and the first review hasn't started yet.

### `POST /v1/runs`

Optional field `review`:
- omitted or `null`: inherit the project's setting for `repo` (default off)
- `"off"`: explicitly off (overrides project setting)
- `"auto"` or `{"agent": null}`: auto pairing
- `{"agent": "codex", "model": "", "effort": null}`: explicit reviewer (`model` and `effort` optional; empty `model` means default model for that agent)

### `PUT /v1/runs/:id/review`

- Request: `{"review": "off" | "auto" | null | {"agent": null} | {"agent": "codex", "model"?: "", "effort"?: null}}`
- Response (`200 OK`): the thread's root `Run`.

### `POST /v1/runs/:id/review`

- Request (optional body, empty or `{}` allowed):
  ```json
  { "agent": "codex", "model": "", "effort": null }
  ```
- Response (`202 Accepted`): `{"id": "<uuid>", "status": "queued"}`.
- Errors: `409` if the thread is still running, has no succeeded latest work run, or already has 6 reviews; `400` if the named agent is the work agent, missing or signed out on the machine, or if no other agent is available on the machine.

### `GET /v1/project-settings` and `PUT /v1/project-settings`

- `GET` response (`200 OK`):
  ```json
  [
    {
      "repo": "github.com/foodaka/side-fleet",
      "review": {"agent": null},
      "pairing": {"claude": "antigravity"},
      "updated_at": "2026-12-07T08:50:00Z"
    }
  ]
  ```
- `PUT` request:
  ```json
  {
    "repo": "github.com/foodaka/side-fleet",
    "review": "off" | "auto" | {"agent": "codex", "model": "", "effort": null},
    "pairing": {"claude": "codex"}
  }
  ```
  (`pairing` optional or `null` to reset to defaults; empty `{}` is stored as `null`; setting `review: "off"` with no pairing removes the row).
- `PUT` response (`200 OK`): the full `Vec<ProjectSettings>` list for the org, matching `PUT /v1/project-icons`.

### Run events

- `review_started` (on the review run, only when a fallback reviewer was picked):
  ```json
  {"agent": "antigravity", "wanted": "codex", "fell_back": true, "machine": "move37"}
  ```
- `review_verdict` (on the review run, when it succeeds):
  ```json
  {
    "verdict": "ship",
    "summary": "...",
    "reasons": ["..."],
    "checks": [{"name": "...", "ok": true, "note": "..."}],
    "review_of": "<work-run-uuid>",
    "agent": "codex"
  }
  ```
- `review_skipped` (on the work run):
  ```json
  {
    "reason": "no_other_agent" | "cap",
    "wanted": "codex",
    "machine": "move37",
    "message": "move37 has no other agent to review with"
  }
  ```

### Inbox reasons

- `review_ship`: `"Reviewed: ready to ship"`
- `review_fix`: `"Reviewed: needs fixes"`
- `review_start_over`: `"Reviewed: start over"`

## Notes and items to check on compile / integration

1. **Migration number (`0047_cross_model_review.sql`)**: Shell commands and directory listing were unavailable in this mode, so `0047` was taken directly from the spec. Before running tests, confirm `0046` is the latest migration on `main` (and rename `0047_cross_model_review.sql` if a newer migration already exists).
2. **`RunSummary.review.verdict` shape**: Returned as the full verdict object (`{verdict, summary, reasons, checks}` or `null`), matching `Run.verdict`. Double-check against the parallel `web/` branch in case `web/src/lib/sf/review.ts` expected a bare verdict string (`"ship" | "fix" | ...`) instead of the object.
3. **`Run.review` omitted when `None`**: Because `RunSummary` flattens `Run` and also has a `review` field, `Run.review` uses `skip_serializing_if = "Option::is_none"` and `db::list_runs` moves `run.review.take()` into `RunSummary.review.setting` so JSON never has duplicate `"review"` keys. On `GET /v1/runs/:id`, a run with review off omits the `"review"` key (falsy/`undefined` in JS); if the web app checks `run.review === null` strictly, use `run.review ?? null` or `!run.review`.
4. **`review_started` and `review_skipped` extra fields**: Added `machine` to `review_started` (so the web page can show `"Codex isn't on move37, so Claude Code reviewed"`) and `message` to `review_skipped` (in addition to `reason`, `wanted`, `machine`).
5. **Verdict parsing placement**: `parse_verdict`, storing `runs.verdict`, and appending `review_verdict` happen inside `db::finish_run` right before appending `status: succeeded`, so live SSE streams receive `review_verdict` before `end`, and `inbox::watch` always sees `runs.verdict` on the first query.
6. **Untested compilation**: Because shell commands are disabled in this mode, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` have not been run yet.
