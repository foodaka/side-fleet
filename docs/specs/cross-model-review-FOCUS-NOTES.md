# Cross-model review: focus notes (server)

## What was built

- `crates/server/src/review.rs`:
  - Added `pub const MAX_FOCUS_CHARS: usize = 1000;`.
  - Added `pub fn clean_focus(raw: Option<&str>) -> Result<Option<String>, String>`: trims whitespace, collapses runs of whitespace and newlines into single spaces, returns `Ok(None)` when absent or empty, and rejects notes longer than 1000 characters (counting Unicode scalar values, not bytes).
  - Added `pub focus: Option<String>` to `ReviewContext`. When set, `prompt(&ReviewContext)` adds a focus paragraph after the task and later user messages and before the numbered review and verdict instructions, placing the note inside a single-line blockquote (`> <note>`) with a reminder that it does not change the rules (do not edit, commit, or push) or the JSON verdict format. When unset or blank, `prompt` output is byte for byte unchanged.
  - Added `pub focus: Option<String>` to `StartReview` and wired `start_review_tx` to forward it to `ReviewContext`. Automatic reviews in `after_finish_inner` pass `focus: None`.
  - Added unit tests for `prompt` (with and without focus, blank focus, ordering, rule retention) and `clean_focus` (None, empty, whitespace-only, trimming, newline and whitespace collapsing, 1000 chars ok, 1001 chars error, multibyte characters).
- `crates/server/tests/review_actions.rs`:
  - Added integration tests covering manual review with `{"focus": "focus on the migration"}`, body without focus (`{}`), whitespace-only focus, `{"agent": "codex", "focus": "..."}` combined, 1001-character focus returning `400` without queueing a run, and automatic review (`review: "auto"`) having no focus.
- Wiring in `models.rs` and `routes.rs`:
  - `StartReviewRequest` takes `#[serde(default)] pub focus: Option<String>`.
  - `start_run_review` calls `crate::review::clean_focus(req.focus.as_deref()).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?` and passes `focus` into `crate::review::StartReview`.

## Request shape

`POST /v1/runs/:id/review` accepts an empty body or a JSON object where all fields are optional:

```json
{
  "agent": "codex",
  "model": "",
  "effort": null,
  "focus": "focus on the migration"
}
```

## Error text

When `focus` has more than 1000 characters after trimming and collapsing whitespace, the endpoint returns HTTP `400` with:

```json
{
  "error": "the focus note is too long (1001 characters; the limit is 1000)"
}
```

In general, for length `N > 1000`: `the focus note is too long (N characters; the limit is 1000)`.

## Ready-to-paste `docs/API.md` paragraph

`POST /v1/runs/:id/review` takes an optional JSON body `{agent?, model?, effort?, focus?}` and
answers `202 {id, status}` with the review run it queued. When `focus` is set, Sidefleet trims it,
collapses runs of whitespace and newlines into single spaces, and adds it as a quoted focus note in
the reviewer's prompt (empty counts as none; more than 1000 characters answers `400`).

Server round done.
