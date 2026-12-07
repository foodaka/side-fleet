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

- While something runs, Review is hidden on the run page, as you asked. The spec says disabled with
  the reason.
- The Pull requests page doesn't know whether a thread can be reviewed, so every open row with a
  thread has the button and the server's error says why not.
- "Sent to Claude Code" lasts until the page reloads. After that the card shows no button.
- No before and after screenshots, and nothing in `macos/` (the spec leaves the Mac app out).

Web round done.
