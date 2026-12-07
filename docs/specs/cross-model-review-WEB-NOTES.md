# Cross-model review: web notes

Summary of the web side built against `docs/specs/cross-model-review.md` without touching server, Mac, site, or build output files.

## What was built

- **Types (`web/src/lib/sf/types.ts`)**: added `ReviewSetting`, `VerdictKind`, `VerdictCheck`, `Verdict`, `ReviewStatus`, `ReviewState`, `ProjectSettings`, optional `review_of`, `review`, `verdict` fields on `Run`, optional `review` (`ReviewState`) on `RunSummary` (via `Omit<Run, 'review'>`), and `review_ship`, `review_fix`, `review_start_over` on `InboxReason`.
- **Pure helpers and unit tests (`web/src/lib/sf/review.ts`, `web/src/lib/sf/review.test.ts`, `web/tsconfig.json`)**: zero-import module exporting `DEFAULT_PAIRING`, `MAX_AUTO_REVIEWS`, `MAX_REVIEWS`, `FALLBACK_ORDER`, `defaultPairing`, `reviewerFor`, `verdictLabel`, `verdictTone`, `fixMessage`, `reviewState`, `stripVerdictBlock`, `settingChoice`, `isReviewEnabled`, and `toApiReview`, plus Node tests using `node:test` and `node:assert/strict`. Enabled `noEmit` and `allowImportingTsExtensions` in `web/tsconfig.json` so `review.test.ts` can import `./review.ts` for both `node --test` and `svelte-check`.
- **Project settings store and dialog (`web/src/lib/sf/projects.svelte.ts`, `web/src/lib/sf/ui/ReviewSettings.svelte`)**: loads `/v1/project-settings` alongside `/v1/project-icons`, tracks `reviewAvailable` (false on 404 so all review UI hides against older servers), saves via `PUT /v1/project-settings`, and exposes `ReviewSettings.svelte` (default mode Off / Auto / specific agent, plus one pairing select per work agent).
- **New task composer (`web/src/lib/sf/ui/ComposerOptions.svelte`, `web/src/routes/+page.svelte`)**: added the "Review" submenu (Off, Auto with "<reviewer> reviews <work agent>", and only the other agents installed on the target machine(s), disabling signed-out ones; when no other agent is installed, shows Off and "No other agent on `<machine>` to review with"), defaulting to the selected repo’s project setting, showing a short confirmation line under the composer when a usable reviewer is available, and sending `review` in `POST /v1/runs`.
- **Thread page (`web/src/lib/sf/thread.svelte.ts`, `web/src/lib/sf/thread/VerdictCard.svelte`, `web/src/lib/sf/thread/TurnView.svelte`, `web/src/routes/runs/[id]/+page.svelte`, `web/src/lib/components/ai-elements/conversation/`)**:
  - Handles `review_started`, `review_verdict`, and `review_skipped` SSE events, plus `sync()` after a live work run finishes so an automatically queued review run streams in without a reload.
  - Renders review turns with a "Review by <agent>" heading (agent icon, model, effort, time) and fallback note when `review_started.fell_back` is true.
  - Strips the final fenced `json` verdict block from a review turn’s text (`stripVerdictBlock`) once the run has a verdict so `VerdictCard.svelte` does not repeat it, keeping earlier prose and code blocks intact.
  - Keeps finished work-plus-review threads scrolled to the top on open (`follow={false}` on `ConversationContent` and `scrollToTop` on `StickToBottomContext`) so `StickToBottomContext` does not scroll the work run’s heading and text off the top of the viewport, while still sticking to the bottom when live or on multi-message chats.
  - Renders `VerdictCard.svelte` with coloured verdict pill, summary, reasons list, checks with tick or cross, and "Send to <work agent>" button for `fix` and `start_over` (hidden for `ship` and `unknown`).
  - Shows "The review didn’t finish" with error detail when a review run fails or stops without a verdict.
  - Shows the muted `review_skipped` note under the work run’s turn.
  - Adds "Review now" with a reviewer picker menu (default: pairing; unavailable/signed-out agents on the thread’s machine disabled) when finished and below `MAX_REVIEWS`, and the "Review when it finishes" switch calling `PUT /v1/runs/:id/review`.
  - Shows "In review" in the thread header status pill while a review run is queued or running.
- **Task list, overview, and inbox (`web/src/lib/sf/ui/RunList.svelte`, `web/src/routes/runs/+page.svelte`, `web/src/lib/sf/inbox.svelte.ts`)**:
  - Shows "In review" status while a review is queued or running (also in Overview and mobile Recent list).
  - Shows a small verdict icon next to the title once a verdict is present.
  - Adds "Review settings…" to the project menu (when `projects.reviewAvailable` is true) and mounts `ReviewSettings.svelte`.
  - Maps `review_ship`, `review_fix`, and `review_start_over` inbox reasons to short labels, tones, and urgencies.

## API endpoints and fields used

- `GET /v1/project-settings` -> `[{ repo, review, pairing, updated_at }]`
- `PUT /v1/project-settings` -> `{ repo, review: "off" | "auto" | { agent, model, effort }, pairing }`
- `POST /v1/runs` -> optional `review: "off" | "auto" | { agent, model, effort }` (omitted when the server doesn’t serve `/v1/project-settings`)
- `PUT /v1/runs/:id/review` -> `{ review: "off" | "auto" | { agent, model, effort } }`, returns updated root `Run`
- `POST /v1/runs/:id/review` -> `{}` or `{ agent }`, returns `{ id }` (or `Run` with `id`)
- `POST /v1/runs/:id/messages` -> `{ task, agent, model, effort }` when clicking "Send to <work agent>"
- `Run` fields: `review_of?`, `review?`, `verdict?`
- `RunSummary` field: `review?: { setting?, state?, agent?, verdict? }`
- Run SSE events:
  - `review_started`: `{ agent, wanted, fell_back, machine? }`
  - `review_verdict`: `{ verdict, summary, reasons, checks, review_of, agent }`
  - `review_skipped`: `{ reason, wanted, machine }`
- Inbox reasons: `review_ship`, `review_fix`, `review_start_over`

## Ambiguities and defensive choices

- **Wire vs stored `review` shape**: the spec shows `"off" | "auto" | { agent, model, effort }` for requests, and `null` / `{ agent: null }` in the database column. Requests always send `"off"`, `"auto"`, or `{ agent, model, effort }`, while reads accept both forms (`null`, `'off'`, `'auto'`, `{ agent: null }`, `{ agent: 'codex', ... }`).
- **`RunSummary.review.verdict` shape**: the spec notes `{ setting, state, agent, verdict }` without specifying whether `verdict` is just the string (`"ship"`) or the full verdict object (`{ verdict: "ship", summary, ... }`). `reviewState()` accepts both.
- **`PUT /v1/project-settings` response and `pairing` payload**: `projects.saveReviewSettings` accepts either a single `ProjectSettings` object or a `ProjectSettings[]` array back from `PUT`, and always sends the full 4-agent `pairing` map so resetting a row back to its default overwrites any earlier override unambiguously.
- **Older servers without this feature**: `projects.reviewAvailable` starts `false` and turns `true` only once `GET /v1/project-settings` succeeds; on the thread page we also check `'review' in root || 'review_of' in root` so direct deep links don’t flash or wait on project settings. Every new field is optional and every new UI piece hides when absent.
- **`POST /v1/runs/:id/review` response**: handled via `Thread.#action`, which reads `r.id` and fetches `GET /v1/runs/${r.id}`, so it works whether the server returns `{ id }` or a full `Run`.
- **Server notes**: `docs/specs/cross-model-review-SERVER-NOTES.md` was not present in this worktree, so the spec’s shapes are kept.
- **Untested build**: shell commands are disabled in this run, so `pnpm --dir web check`, `pnpm --dir web build`, and `node --test web/src/lib/sf/review.test.ts` still need to be run after these follow-up fixes.
