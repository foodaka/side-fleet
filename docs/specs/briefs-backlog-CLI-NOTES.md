# Briefs backlog: CLI and server notes

## What was built

1. **Saved baseline files and spec**
   - Saved `docs/specs/briefs-backlog.md` and `docs/specs/sidefleet-init.md`.
   - Restored `crates/cli/src/init.rs`, `crates/cli/src/main.rs`, `crates/cli/Cargo.toml`, and `crates/cli/templates/init/briefs/TEMPLATE.md` from the attached `feat/sidefleet-init` baseline.

2. **Shared CLI fleet helpers (`crates/cli/src/fleet.rs`)**
   - Extracted `checkout_root`, `repo_root`, `origin_remote_url`, `repo_identity`, `parse_env_file`, `read_worker_env`, `env_nonempty`, `control_url`, `api_token`, `connection`, `request_error`, origin/connection messages, and the shared test `ENV_LOCK`/`EnvGuard` out of `crates/cli/src/init.rs`.
   - Updated `crates/cli/src/init.rs` to use `crate::fleet` while preserving its behavior, `include_str!` templates, and unit tests.

3. **CLI `sidefleet brief` (`crates/cli/src/brief.rs`, `crates/cli/src/main.rs`, `crates/cli/Cargo.toml`, `README.md`)**
   - Added `serde` and `sha2` (both already workspace dependencies) to `crates/cli/Cargo.toml`.
   - Implemented `sidefleet brief add`, `list`, `queue`, and `done`, plus pure helpers (`parse_front_matter`, `brief_title`, `is_filled_in`, `brief_slug`, `render_template`, `brief_task`, `sha256_hex_bytes`, `discover_briefs`, `add_brief`, `mark_done`, `queue_briefs`) and unit tests including a local Axum/TCP fake control plane.
   - Wired `Cmd::Brief` into `crates/cli/src/main.rs`, skipped repo `.env` loading for `brief` (matching `init`), and added one line for `sidefleet brief` to `README.md`.

4. **Server and core (`0048_briefs.sql`, `crates/core/src/models.rs`, `crates/server/src/briefs.rs`, `crates/server/src/db.rs`, `crates/server/src/routes.rs`, `crates/server/src/auth.rs`, `crates/server/tests/api.rs`, `docs/API.md`)**
   - Added migration `crates/server/migrations/0048_briefs.sql` adding `brief jsonb` and the partial index `runs_brief`.
   - Added `BriefRef`, `Run.brief: Option<Value>`, `CreateRunRequest.brief: Option<BriefRef>`, and `CreateRunRequest.again: bool` in `crates/core/src/models.rs`.
   - Updated `RUN_COLS`, `row_to_run`, `NewRun`, and `create_run` in `crates/server/src/db.rs`.
   - Added `crates/server/src/briefs.rs` with `validate`, `find_conflict`, `GET /v1/briefs`, and unit tests.
   - Wired validation, room rejection, duplicate guard (`409 {error, run_id}`), and `crate::briefs::router()` into `crates/server/src/routes.rs` and `crates/server/src/lib.rs`.
   - Added `GET /v1/briefs` to `Scope::Read` in `crates/server/src/auth.rs` so personal API tokens (`sfa_...`) work with `sidefleet brief list` and `queue`.
   - Added integration tests in `crates/server/tests/api.rs` and a "Briefs" section in `docs/API.md`.

## Exact JSON shapes

### `Run.brief` (on `GET /v1/runs`, `GET /v1/runs/:id`, `GET /v1/runs/:id/thread`)

Omitted when `null` (`#[serde(default, skip_serializing_if = "Option::is_none")]`). When present on a root run:

```json
{
  "path": "briefs/2026-12-07-fix-login.md",
  "title": "Fix the login redirect",
  "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
}
```

### `GET /v1/briefs` (optional `?repo=<identity>`)

Returns a JSON array (newest first, at most 500). All 12 keys are always present (`worker_id`, `finished_at`, and `pr` are `null` when absent):

```json
[
  {
    "repo": "github.com/foodaka/side-fleet",
    "path": "briefs/2026-12-07-fix-login.md",
    "title": "Fix the login redirect",
    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "run_id": "0b0b8a5e-0000-0000-0000-000000000000",
    "state": "succeeded",
    "agent": "claude",
    "model": "sonnet",
    "worker_id": "mac-mini",
    "created_at": "2026-12-07T09:00:00Z",
    "finished_at": "2026-12-07T09:04:12Z",
    "pr": {
      "url": "https://github.com/foodaka/side-fleet/pull/42",
      "state": "open"
    }
  }
]
```

### `POST /v1/runs` duplicate conflict (`409 Conflict`)

```json
{
  "error": "this brief is already queued",
  "run_id": "0b0b8a5e-0000-0000-0000-000000000000"
}
```

When the latest run for the brief already succeeded and `again` is `false`, the response is `409 Conflict` with `"error": "this brief already succeeded"` and `"run_id"`.

## Uncertainties and notes

1. **Default model for `claude` in `sidefleet brief queue`:** `Agent::Claude.check_model("")` in `crates/core/src/agent.rs` rejects an empty model string (and has a unit test asserting that). When neither `--model` nor front matter sets a model and the agent is `claude`, `brief queue` sends `"sonnet"` (matching `crates/server/src/mcp.rs` and `crates/server/src/db.rs`), while other agents (`codex`, `opencode`, `antigravity`) receive `""` for the machine's default.
2. **Duplicate guard error text for succeeded briefs:** The spec gives `"this brief is already queued"` for active (`queued`/`running`) briefs and says to return 409 for succeeded briefs too unless `again: true`. Active conflicts return `"this brief is already queued"` and succeeded conflicts return `"this brief already succeeded"`, both with `"run_id"`. Active conflicts return 409 even when `again: true`.
3. **API token scope for `GET /v1/briefs`:** Added `["v1", "briefs"]` to `Scope::Read` in `crates/server/src/auth.rs` because `sidefleet brief list` and `sidefleet brief queue` authenticate with `SIDEFLEET_API_TOKEN` (`sfa_...`), which would otherwise receive `403`.
4. **Uncompiled environment:** Shell commands (`cargo`, `git`) were unavailable in this environment, so `cargo clippy` and `cargo test` have not been executed here. Also note `crates/cli/src/init.rs` expects `feat/sidefleet-init` (its template files under `crates/cli/templates/init/` and `pub` visibility on `sidefleet_worker::detect::SKIP_DIRS`).

Review round is done.
Check fixes done: clippy and the URL credentials auth header.
API test fixed: seeded the agent session before the follow-up.
