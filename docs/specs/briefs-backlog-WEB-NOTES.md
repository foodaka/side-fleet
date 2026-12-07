# Briefs backlog: web notes

## What was built

- **Types (`web/src/lib/sf/types.ts`)**: added `BriefRef`, `BriefPr`, `BriefRow` and optional `Run.brief?: BriefRef | null`.
- **Pure helpers and tests (`web/src/lib/sf/briefs.ts`, `web/src/lib/sf/briefs.test.ts`, `web/tsconfig.json`)**:
  - `briefs.ts` has no imports so `node --test` can run `briefs.test.ts` straight against it.
  - Covers grouping into the five buckets (`Running`, `Queued`, `Ready`, `Failed`, `Done`), grouping by project, group and PR state labels, file name and fallback title helpers, active count (`running` + `queued`), empty-state commands (`sidefleet brief add "<title>"` and `sidefleet brief queue`), and `#/briefs?repo=` URL helpers.
  - Added `"noEmit": true` and `"allowImportingTsExtensions": true` to `web/tsconfig.json` under `compilerOptions` for `svelte-check`.
- **Shared briefs store (`web/src/lib/sf/briefs.svelte.ts`)**: polls `GET /v1/briefs` for the sidebar badge and detects older control planes. On a 404, marks briefs unavailable and stops polling so the Briefs link, project menu item and task tags stay hidden.
- **Briefs page (`web/src/routes/briefs/+page.svelte`)**:
  - Supports `#/briefs` and `#/briefs?repo=<identity>` (requests `GET /v1/briefs?repo=...` when filtered), plus client-side search, a project filter dropdown, and a manual refresh button.
  - Renders one section per project, with non-empty groups in order: `Running`, `Queued`, `Ready`, `Failed`, `Done`.
  - Each row shows the brief title (linking to `#/runs/<run_id>`), file path, agent icon and name, machine name, age, PR state pill when present, and a "Queue again" button on failed/stopped rows.
  - "Queue again" fetches the previous root run (`GET /v1/runs/<run_id>`) to read its task text and settings, then posts `POST /v1/runs` with `again: true` and `brief`.
  - Empty state uses the exact copy from the spec: `No briefs yet. Write one with \`sidefleet brief add "<title>"\`, then run \`sidefleet brief queue\`.`
- **Navigation and task tags**:
  - `web/src/lib/sf/ui/Sidebar.svelte` and `web/src/routes/+layout.svelte`: "Briefs" nav link (and collapsed rail icon) with the count of running plus queued briefs, hidden when `GET /v1/briefs` returns 404.
  - `web/src/lib/sf/ui/RunList.svelte`: "Briefs" item in each project’s menu opening `#/briefs?repo=<repo>`, small "Brief" + file name tag on brief tasks, and sidebar search matching brief paths and titles.
  - `web/src/routes/runs/+page.svelte`: small "Brief" + file name tag on brief tasks in the Overview list.
  - `web/src/routes/runs/[id]/+page.svelte`: small "Brief" + file name pill in the thread header linking back to `#/briefs?repo=<repo>`.

## API endpoints and fields used

- **`GET /v1/briefs`** and **`GET /v1/briefs?repo=<identity>`**:
  - Expects an array of `BriefRow`: `repo`, `path`, `title`, `sha256`, `run_id`, `state`, `agent`, `model`, `worker_id`, `created_at`, `finished_at`, `pr` (`{ url, state }`, plus optional `number` and `draft` if included).
  - Treats HTTP 404 as "feature unavailable on this server" and hides all briefs UI.
- **`GET /v1/runs/<id>`** (on "Queue again"):
  - Reads `task`, `agent`, `model`, `effort`, `repo`, `permission_mode`, `isolation`, `failover`, `pinned_worker_id`, `brief`.
- **`POST /v1/runs`** (on "Queue again"):
  - Sends `{ task, agent, model, effort, repo, permission_mode, isolation, failover, worker_id, brief, again: true }`.
  - Expects `{ id }` on success; handles HTTP 409 as "Already queued" and refreshes.
- **`GET /v1/runs`** and **`GET /v1/runs/<id>/thread`**:
  - Reads optional `brief?: { path?, title?, sha256? } | null` on root runs for the task list and thread page tags.

## Things to double-check when integrating

- **Merged PR vs. non-succeeded state**: `briefGroupOf` puts `running` and `queued` first, then `pr?.state === 'merged'` in `Done`, then `succeeded` in `Ready`, then `failed`/`stopped` in `Failed`. If a thread somehow had a merged PR and a failed state, it will land in `Done` rather than `Failed` so it won’t offer "Queue again".
- **PR number and draft on `GET /v1/briefs`**: the spec defines `pr` as `{ url, state }`. The UI works with just `{ url, state }` and will also show `#<number>` and `Draft` if the server includes optional `number` and `draft` fields.
- **Worker pinning on "Queue again"**: "Queue again" forwards `prev.pinned_worker_id` (not `prev.worker_id`) as `worker_id`, so a failed run that wasn’t pinned can be picked up by any free machine on retry.
- **Checks not run in this environment**: shell commands (`pnpm`, `node`, `svelte-check`, `vite build`) were unavailable here, so `pnpm --dir web check`, `pnpm --dir web build`, and `node --test web/src/lib/sf/briefs.test.ts` still need to be run.

Review round done: addressed findings 8, 9 (web), 10, 11 (web), 13 and 18 (fixed `svelte-check` in-flight guard).
