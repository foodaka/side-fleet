# Review button and "Fix this": web notes

Nothing here has been compiled or run. I had no shell, so `check`, `build` and the tests are yours
to run.

## What I built

**Review button.** `ui/ReviewButton.svelte` starts a review, disables itself while it starts and
shows the server's error in a toast. It is used in three places:

- The run page's header, in place of "Review now". It says "Review", or "Review again" when the
  latest work run has a review, and has the menu of reviewers next to it.
- The pull request section: "Review with Codex" at the end of the checks line, for an open pull
  request. If the pull request has no checks, it gets a line of its own.
- The Pull requests page: "Review" next to the task chip on open rows that name a thread. It posts
  with no body and has no menu.

In the menu, an agent that isn't installed, is signed out, is at its usage limit or is suspended is
disabled with the reason. The old menu only knew the first two.

**Fix this.** `VerdictCard.svelte` shows "Fix this" or "Start over" with "with Claude Code" beside
it. It calls `thread.fix()`, which posts to `/v1/runs/<review id>/fix` with no body. It says
"Sending…" while it sends and "Sent to Claude Code" afterwards. `sendFixes`, `onsendfixes`,
`fixMessage` and its tests are gone.

## Files

| File | Change |
|---|---|
| `web/src/lib/sf/ui/ReviewButton.svelte` | New |
| `web/src/lib/sf/review.ts` | `fixMessage` out. `reviewButtonLabel`, `reviewerBlocked`, `reviewerChoices`, `likelyReviewer`, `canFix` and `fixLabel` in |
| `web/src/lib/sf/review.test.ts` | Tests for those; the `fixMessage` ones removed |
| `web/src/lib/sf/thread.svelte.ts` | `latestReview` and `fix()` |
| `web/src/lib/sf/thread/VerdictCard.svelte` | "Fix this" |
| `web/src/lib/sf/thread/TurnView.svelte` | Passes `isLatestReview`, `canAct` and `onfix` to the card |
| `web/src/lib/sf/thread/PrSection.svelte` | The four optional props and the action |
| `web/src/routes/runs/[id]/+page.svelte` | Uses the above; the old markup removed |
| `web/src/routes/pulls/+page.svelte` | The row button |

`types.ts` and `cross-model-review.md` are copies of your attachments with no edits.

## Please check

1. **Copies.** I retyped the attachments with the Write tool. Diff the changed files against your
   branch: anything outside the changes above is a copying mistake.
2. **Empty body.** The Pull requests page sends `POST /v1/runs/:id/review` with no body and no
   `Content-Type`, and `/fix` is the same. The server has to accept that. A plain axum `Json<T>`
   would refuse it.
3. **After a push or merge.** The spec's server check refuses "Fix this" once any run was created
   after the review, and a pull request push is a run. So the page hides the button then too. If
   the server ends up counting only agent runs, loosen `latestReviewId` in the run page.
4. **The named reviewer.** When the paired agent can't run on the machine, the button names the
   first agent in the fallback order that can. The default press still sends no agent, so the
   server decides. The page doesn't know about a machine it can't see.
5. **Phones.** The button is where "Review now" was, near the end of the header line, which scrolls
   sideways on a phone. It may need to move up next to the title.

## Not done

- The Pull requests page leaves the review cap and failed work to the server's error. It also can't
  tell that a thread is busy or a teammate's when the thread isn't in the task list (archived, or
  past the latest 100).
- "Sent to Claude Code" lasts until the page reloads. After that the card shows no button.
- No before and after screenshots, and nothing in `macos/` (the spec leaves the Mac app out).

## After the review

Not compiled or run either.

1. `ReviewButton` has `why`: on your own threads it stays visible while something runs or a message is unsent, disabled with the reason (header and pull request section). It is still hidden at the cap.
2. Pull requests page: hidden on a teammate's thread, disabled while the thread is queued or running, and "Review started" from a successful press until the task list refreshes.
3. When every other agent is blocked, the button is disabled with "No other agent can review on this machine".
4. `fix()` counts as sent once the POST returns. If loading the run then fails it runs `sync()`, since nothing else would at that point.
5. "Review again" shows in all three places; the Pull requests page works it out with the new `hasReviewOfLatestWork`.
6. `outline` (Pull requests page) and `text` (pull request section) are used, so they stay. I removed the menu button's styles for them, which never ran.

I read the files again afterwards, and all six are in the worktree.

Web round done.
