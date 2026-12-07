# Web onboarding for agent files: implementation notes

## What was built

1. **`web/src/lib/sf/agentFiles.ts`** (no imports, plain TypeScript for `node --test`):
   - `NEW_PROJECT_QUESTIONS` (10 optional questions with example placeholders) and `FALLBACK_QUESTIONS` (4 gap questions).
   - `slug(name)`, `localDate(now)`, `treePreview(projectSlug)`, and `canOpenPr(repoIdentity)`.
   - `newProjectTask(answers, { project, slug, date, firstBrief })`, `surveyTask()`, `writeTask(answers, { project, slug, date, questions })`, and `prBody({ project, kind, conflicts })`.
   - `parseSurvey(text)` extracting the last fenced `json` block, clamping questions to 3..5 (padding with fallback questions or cutting at 5), and falling back cleanly when no valid block is found.
2. **`web/src/lib/sf/agentFiles.test.ts`**:
   - `node:test` and `node:assert/strict` tests importing `./agentFiles.ts`, covering `slug`, `treePreview`, `newProjectTask` (answered vs skipped questions, never-overwrite rule, `@AGENTS.md` exception, no commit/push, optional first brief), `surveyTask`, `writeTask` (source citations and `## Conflicts` in `brain/decisions.md`), `parseSurvey` (last block, clamping 3..5, fallback on missing/broken JSON), and `canOpenPr`.
3. **`web/src/lib/sf/agentFiles.svelte.ts`** and **`web/src/lib/sf/state.svelte.ts`**:
   - `agentFilesPr` store persisted in `localStorage` under `sidefleet_agent_files_pr`. Watches setup runs and calls `POST /v1/runs/:rootId/pr` (`title: 'Add agent files'`) once on `succeeded` (dropping the entry first so it cannot fire twice) when `canOpenPr(repo)` is true, toasts on error, drops `failed`/`stopped` runs, and polls runs missing from `fleet.runs` (such as follow-up write runs) via `GET /v1/runs/:id` at most once every 10 seconds.
   - Shared `pickAgentFor(worker)` helper picking the saved `sidefleet_agent` if installed and signed in on that machine, else the first usable agent of `claude`, `codex`, `antigravity`, `opencode`, with its saved model from `modelKey` or the default.
   - Added `fleet.agentFilesRepo` (`string | null`) to `Fleet` (and cleared it on `switchOrg`).
4. **`web/src/lib/sf/ui/AgentFilesInterview.svelte`**:
   - Shared interview list taking `questions` and bindable `answers`, rendering one labelled `Textarea` with placeholder per question and a "Skip" link that clears and collapses the question (with an "Answer" link to bring it back).
5. **`web/src/lib/sf/ui/AddAgentFiles.svelte`**:
   - Existing-project dialog opened by `fleet.agentFilesRepo`: `intro` (what it does, machine/agent, "Nothing is overwritten", Start) -> `reading` (read-only `plan` run streamed via `followRun`, spinner, link to watch the task) -> `gaps` (summary, found list, conflicts in a muted box, `AgentFilesInterview` with parsed questions) -> sends `POST /v1/runs/:rootId/messages` with `permission_mode: 'acceptEdits'`, registers the follow-up run with `agentFilesPr.watch`, closes, and opens `#/runs/<rootId>`.
6. **`web/src/lib/sf/ui/NewProject.svelte`**:
   - Added the "Set up agent files for this repo" switch and tree preview under the name field (on by default for empty repos, off for clones with the existing-files note).
   - When the switch is off, keeps the existing create/clone flow unchanged.
   - When on, continues into the 10-question interview step, then the first-brief step, then starts the setup run (`acceptEdits`, `worktree`), registers it with `agentFilesPr.watch`, optionally starts the first-brief run on the same machine and agent, and navigates to the brief task (or setup task when blank).
7. **`web/src/lib/sf/ui/RunList.svelte`** and **`web/src/routes/+layout.svelte`**:
   - Added "Add agent files…" with the `Sparkles` icon to each project's menu (disabled when no online machine of yours has the repo), setting `fleet.agentFilesRepo`.
   - Mounted `<AddAgentFiles />` beside `<NewProject />` and called `agentFilesPr.check(fleet.runs)` from an `$effect`.

## Things to check when running verification

- **Tests and build were not run here** (shell commands are disabled in this mode). Please run:
  - `node --test web/src/lib/sf/agentFiles.test.ts`
  - `pnpm --dir web check`
  - `pnpm --dir web build`
- **`.ts` import in `agentFiles.test.ts` under `svelte-check`**: `agentFiles.test.ts` imports `./agentFiles.ts` so Node 24 runs it directly, and `web/tsconfig.json` includes `src`. If `$app/tsconfig` does not enable `allowImportingTsExtensions`, `svelte-check` may report `TS5097` on that import; adding `"allowImportingTsExtensions": true` to `web/tsconfig.json` (or excluding `*.test.ts` from `tsconfig.json`) will resolve it.
- **Survey reply text extraction**: `AddAgentFiles.svelte` collects `assistant_text` and `result` SSE events from `followRun` and also falls back to `GET /v1/runs/:id`'s `result.result` string if needed. Worth spot-checking against a real `plan`-mode run on each agent (`claude`, `codex`, `antigravity`, `opencode`) to confirm the fenced JSON block comes through in one of those fields.
- **PR description for existing projects**: `agentFilesPr` builds the PR body from the survey's `conflicts` list and a short note pointing at the diff for the exact files added or appended to, because the run summary does not carry the changed-file list. If you want the exact file list inside the PR body itself, `agentFilesPr` could either omit `body` (letting the worker/agent write it when `can_manage_prs` is set) or fetch the run's diff events first.
