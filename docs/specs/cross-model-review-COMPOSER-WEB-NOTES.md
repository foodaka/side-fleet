# Cross-model review composer and `/review` web notes

## What was built

1. **Review picker in the new task composer**
   - Created `web/src/lib/sf/ui/ReviewPicker.svelte` as a toolbar pill reading `Review: Off`, `Review: Auto`, or `Review: <Agent>` with a radio dropdown menu: `Off`, `Auto` (showing the pairing hint, e.g. `Codex reviews Claude Code`), and every other agent with disabled reasons when missing, signed out, at a usage limit, or suspended on the target machine(s).
   - Styled the pill muted (`text-muted-foreground`) when it matches the project's default and in normal text colour (`text-foreground`) when overridden for the task.
   - Placed `ReviewPicker` right after `AgentModelPicker` in `web/src/routes/+page.svelte` (hidden when `projects.reviewAvailable` is false) and kept `review` request resolution via `toApiReview`.
   - Removed the Review submenu, its props, and unused imports from `web/src/lib/sf/ui/ComposerOptions.svelte` and updated `+page.svelte` accordingly.
   - Added pure helpers `reviewChoiceFor` and `reviewPillLabel` in `web/src/lib/sf/review.ts` with unit tests in `web/src/lib/sf/review.test.ts`.

2. **`/review` command in the reply composer**
   - Added pure `parseReviewCommand(text, knownAgents)` in `web/src/lib/sf/review.ts` supporting bare `/review`, agent by id or display name (case-insensitive, including two-word `claude code`), agent plus focus note, and focus note only, while returning `null` for non-commands such as `/reviewer`. Covered all cases in `web/src/lib/sf/review.test.ts`.
   - Extended `Thread.startReview` in `web/src/lib/sf/thread.svelte.ts` to accept an optional `focus` string and include trimmed non-empty `focus` in the `POST /v1/runs/:id/review` body.
   - Updated `web/src/routes/runs/[id]/+page.svelte` so submitting a `/review` command when the thread can be reviewed now calls `thread.startReview({ agent?, focus? })` instead of queuing a reply, validates that a named agent is not the work agent or blocked on the machine (showing a toast and keeping the draft), shows server errors as a toast while keeping the draft, and clears the box only on success. When the thread cannot be reviewed now, the text sends as a normal reply.
   - Extended `web/src/lib/sf/ui/SlashMenu.svelte` with an optional `extra` list of local commands (`{ name, description, usage }`), shown first, filtered by the query, deduplicated against machine commands, and available even when the selected agent is not Claude Code or no machine list is loaded yet. Passed the `/review` hint from `web/src/routes/runs/[id]/+page.svelte` only when the thread can be reviewed now.

## Files changed

- `web/src/lib/sf/review.ts` (copied from attachment, then edited)
- `web/src/lib/sf/review.test.ts` (copied from attachment, then edited)
- `web/src/lib/sf/ui/ReviewPicker.svelte` (new)
- `web/src/lib/sf/ui/ComposerOptions.svelte` (copied from attachment, then edited)
- `web/src/routes/+page.svelte` (copied from attachment, then edited)
- `web/src/lib/sf/thread.svelte.ts` (copied from attachment, then edited)
- `web/src/lib/sf/ui/SlashMenu.svelte` (edited in place)
- `web/src/routes/runs/[id]/+page.svelte` (copied from attachment, then edited)
- `docs/specs/cross-model-review-COMPOSER-WEB-NOTES.md` (new)

## What was not done

- `web/src/lib/sf/types.ts` was left untouched because no type changes were needed.
- Did not run `pnpm --dir web check`, `build`, or `test` because no shell execution is used in this round.

Web round done.
