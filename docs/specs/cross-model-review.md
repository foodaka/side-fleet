# Cross-model review

Status: spec for the first pull request. Built on `main`, independent of `sidefleet init` and the
briefs backlog.

## Why

One model checking its own work misses the same things it missed while writing it. A second agent
from another lab catches different mistakes. Today people do this by hand: copy the diff into
another tool, ask for a review, paste the answer back. Sidefleet already runs several agents on the
same machine and can switch a thread's agent mid-conversation (`POST /v1/runs/:id/messages` with
`agent`), so it can do the review itself, on the same worktree, before the person's phone buzzes.

The person gets one notification instead of two, and it already says whether the change is ready:
"Reviewed: ready to ship", "Reviewed: needs fixes" or "Reviewed: start over".

## User stories

1. I turn on review for a project once. From then on, every task in that repo that finishes is
   reviewed by a different agent before I'm notified.
2. When I start a single task I can turn review on or off for that task, or pick the reviewer.
3. On any finished thread, review or not, I can press "Review", and again after the fixes. The same
   button sits next to the pull request wherever the page shows one.
4. The review reads my task's own success criteria, runs the repo's checks, and reads
   `brain/taste.md` or `AGENTS.md` when they exist. Its verdict is one of ship, fix or start over,
   with reasons I can read on the phone.
5. When the verdict is fix (or start over), one tap on "Fix this" sends the reasons back to the agent
   that did the work, in the same worktree, as a new message. Only I start it.
6. If the reviewer I want isn't installed or is signed out on that machine, another agent reviews
   instead and the thread says so. If no other agent is there, the thread says the review was
   skipped and why, and I'm notified as usual.
7. Reviews never review reviews, and a thread never ping-pongs between agents on its own.

## Terms

- **Work run**: a run with `kind = 'agent'` that is not a review (`review_of IS NULL`).
- **Review run**: a follow-up in the same thread, with another agent, whose `review_of` is the work
  run it reviews. It runs on the same machine and worktree as the thread (follow-ups are already
  pinned there).
- **Review setting**: `off`, `auto` (use the pairing) or a specific `{agent, model, effort}`.

## Default pairing

| Work agent | Reviewer |
|---|---|
| claude | codex |
| antigravity | codex |
| codex | claude |
| opencode | claude |

A project can override any row (see Project settings). The reviewer is never the work run's own
agent: a setting or pairing that names the same agent is treated as `auto` for that run.

Fallback, when the chosen reviewer can't run on the thread's machine (not discovered there, see
`worker_has_agent`, listed in `capabilities.signed_out` or reported `signed_in: false`, at a usage
limit in `worker_limits`, or suspended in `agents`): try, in this order, `codex`, `claude`,
`antigravity`, `opencode`, skipping the work agent and the one already tried. The first that can
run reviews. If none is left, the review is skipped (see Skips). The model is the one the setting
names, else that agent's default (`default_model(agent)`); the effort is the setting's, else none.

## Turning it on

Resolution, most specific first, done once when a thread's root run is created and stored on the
root run:

1. `review` in `POST /v1/runs`: `"off"`, `"auto"`, or `{"agent": "codex", "model": "", "effort": null}`.
2. The project's setting for the run's repo (forks inherit this too).
3. Off.

A thread's setting can be changed later with `PUT /v1/runs/:id/review` (any run id in the thread)
and body `{"review": "off" | "auto" | {agent, model, effort}}`. It returns the thread's root run.
Turning review on for a `bypassPermissions` thread checks full-access permission on API tokens.

`POST /v1/runs/:id/review` with an optional body `{agent?, model?, effort?}` starts a review now,
on any thread whose latest run is finished (succeeded, failed or stopped) and whose latest work
run succeeded. 409 when the thread is still running or the cap is reached, 400 when the named
agent is the work agent or missing on the machine (same message style as `AgentMissing`). This
works whatever the thread's setting is, and doesn't change it.

## When a review starts automatically

In `routes::finish_run`, when `db::finish_run` returns `Finished`, call
`crate::review::after_finish(&state, org, &run)` before the run's events are published (so the
inbox never sees the thread as "Finished, waiting for your reply" in between). It queues a review
when all of these hold:

- the run succeeded, `kind = 'agent'` and `review_of IS NULL`;
- the thread is not archived, and its root has a review setting other than off;
- no newer run is queued or running in the thread (the person already replied: don't get in the way);
- the thread has fewer than `MAX_AUTO_REVIEWS = 3` review runs;
- a reviewer can be picked (pairing and fallback above).

The review run is created with the existing follow-up path (`db::create_follow_up` with the
reviewer as `agent`, so it gets the thread's transcript as a handoff), extended to set
`review_of`, `failover = false`, and to leave `archived_at`/`snoozed_until` unchanged. It locks the
root run row to avoid double reviews. It uses the latest work run's permission mode, except that
`ask` with an agent that can't ask (`check_ask_agent` fails) becomes `plan`. `created_by` is the
work run's `created_by`. Replies after a review inherit agent, model, effort, permission mode,
failover, and session from the latest work run rather than the review run. A review run that hits a
sign-out mid-run finishes as `failed` instead of requeueing so it doesn't block the thread. Errors
in `after_finish` are logged and never fail the worker's finish call.

## No loops

- A review run is never reviewed (`review_of IS NOT NULL` is excluded).
- Nothing is ever sent back to the work agent automatically. "Fix this" is a button, and only a
  person presses it. A run started by "Fix this" is a normal work run: it is reviewed again only
  when the thread's own setting says so, and it never starts another "Fix this".
- At most `MAX_AUTO_REVIEWS` automatic reviews per thread; "Review now" is still allowed after
  that, up to `MAX_REVIEWS = 6` in total.
- If the person sends the findings back and that run succeeds, it is reviewed again (that's the
  point), until the cap.

## What the reviewer is told

Built by a pure function `review::prompt(ReviewContext)` in `crates/server/src/review.rs`, unit
tested. It says, in plain words:

1. You are reviewing work another agent (name it) just did in this worktree. Don't change any
   files, don't commit, don't push. Only read and run checks.
2. The user's task and later work messages (clipped) are included directly in the prompt so the
   reviewer always sees the success criteria even when the 32 KB transcript is truncated. Quote the
   criteria you checked.
3. Look at the change: `git status` and `git diff <base>` (for integrated room threads,
   `<room-branch>...HEAD` with `git merge-base HEAD origin/HEAD` as fallback; otherwise
   `git merge-base HEAD origin/HEAD`), including untracked files.
4. Read `AGENTS.md`, `CLAUDE.md` and `brain/taste.md` when they exist and check the change
   against them.
5. Run the repo's checks: the ones `AGENTS.md`/`CLAUDE.md` list (a `## Checks` section or
   similar), else the obvious ones for the stack (`cargo test`, `pnpm test`, and so on). Say which
   you ran and what they printed. If commands are blocked in this mode or environment, list each
   check you couldn't run in `checks` with `"ok": false` and a note explaining why, and judge the
   change from the diff and files.
6. End with exactly one fenced `json` block:

```json
{
  "verdict": "ship" | "fix" | "start_over",
  "summary": "one or two sentences",
  "reasons": ["short reason", "..."],
  "checks": [{"name": "cargo test", "ok": true, "note": "212 passed"}]
}
```

`ship`: the criteria are met and the checks pass. `fix`: close, with specific changes needed
(each reason is one change). `start_over`: the approach is wrong; say why and what to do instead.

## The verdict

When a review run finishes, `review::parse_verdict(result_text)` reads the last fenced `json`
block of its final text (`result.result`), including an unclosed final block so a truncated block
cannot let an earlier block win. Valid: `verdict` is one of the three values, `reasons`
is a list of strings (at most 20, each cut to 500 characters), `summary` a string (cut to 1000),
`checks` optional. Anything else gives `{"verdict": "unknown", "summary": <first 300 characters of
the text>}`. It's stored in `runs.verdict` on the review run and published as a run event
`review_verdict` `{verdict, summary, reasons, checks, review_of, agent}`.

A review run that fails or is stopped stores no verdict; the thread page shows "The review didn't
finish" with the error.

## Skips

When a review should start but can't, record a run event `review_skipped` on the work run with
`{reason, wanted, machine, message}`: `reason` is `no_other_agent` ("move37 has no other agent to
review with"), `cap` ("Reviewed 3 times already"), or `failed_to_start`. Nothing else changes: the
thread finishes and notifies as it does today, and live SSE streams drain any post-status events
before sending `end`. When a fallback agent is used, the review run gets `review_started`
`{agent, wanted, fell_back: true, machine}` so the page can say "Codex isn't on move37, so Claude
Code reviewed".

## Notifications and the inbox

Add three reasons at the end of `attention::Reason`:

| Reason | Label |
|---|---|
| `ReviewShip` | Reviewed: ready to ship |
| `ReviewFix` | Reviewed: needs fixes |
| `ReviewStartOver` | Reviewed: start over |

When a thread's latest run is a review run that succeeded with a known verdict, the thread waits
with that reason instead of `Finished`. Verdict `unknown`, or a failed or stopped review run,
waits as `Finished` (the work itself succeeded). Because the review run is queued before the work
run's events are published, the thread is not waiting while the review runs and no "Finished"
push goes out for the work run. The push for the verdict goes through the existing path in
`inbox::touch`. Chat updates (`chat_updates::run_finished`) for a work run that is about to be
reviewed are skipped the same way; the review run's finish sends the update, with the verdict in
the text.

## Project settings

New table and endpoints, next to project icons (`crates/server/src/projects.rs` style):

- `GET /v1/project-settings` returns `[{repo, review, pairing, updated_at}]` for the org.
- `PUT /v1/project-settings` with `{repo, review: "off" | "auto" | {agent, model, effort}, pairing?: {"claude": "codex", ...}}`.
  Validates agent names with `Agent::parse`, models with `check_model`, efforts with
  `check_effort`, and repo like project icons do. `pairing` keys and values are agent names and
  a key can't map to itself.

## Data model

Migration `crates/server/migrations/0047_cross_model_review.sql` (check the latest number on
`main` first and use the next one):

```sql
-- A review run reviews the work run it names; the thread's review setting lives on its root.
ALTER TABLE runs ADD COLUMN review_of uuid REFERENCES runs(id) ON DELETE CASCADE;
ALTER TABLE runs ADD COLUMN review jsonb;   -- on root runs: null = off, {"agent": null|"codex", "model": "", "effort": null}
ALTER TABLE runs ADD COLUMN verdict jsonb;  -- on review runs, once finished
CREATE INDEX runs_review_of ON runs (review_of) WHERE review_of IS NOT NULL;
CREATE INDEX run_events_review_skipped ON run_events (run_id) WHERE kind = 'review_skipped';

CREATE TABLE project_settings (
    org_id     uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    repo       text NOT NULL,
    review     jsonb,          -- null = off; same shape as runs.review
    pairing    jsonb,          -- {"claude": "codex", ...}; null = the default pairing
    updated_by uuid REFERENCES users(id) ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, repo)
);
```

`auto` is stored as `{"agent": null}`. `Run` gets `review_of: Option<Uuid>`, `review:
Option<Value>` and `verdict: Option<Value>` (all `#[serde(default)]`, added to the `RUN_COLUMNS`
list in `db.rs`). `RunSummary` gets `review: Option<Value>`, the thread's review state for the
list: `{setting, state: "running" | "queued" | "done" | "failed" | "skipped", agent, verdict,
review_of, stale}` from the latest review run (or the latest `review_skipped` event), null when
there's none and the setting is off. `review_of` is the id of the work run the latest review
reviewed, and `stale` is `true` when the thread has a newer work run (`kind = 'agent' AND
review_of IS NULL`, created after that `review_of` run) than the one reviewed.

## Web

All copy short, plain, sentence case, no em dashes.

1. **New task composer** (`ComposerOptions.svelte`, sent from `routes/+page.svelte`): a "Review"
   row with Off, Auto ("Codex reviews Claude Code", from the pairing for the chosen agent) and the
   other agents. It defaults to the project's setting and sends `review` with the run.
2. **Thread page** (`routes/runs/[id]/+page.svelte` and `lib/sf/thread/`):
   - A review run's turn is headed "Review by Codex" (agent icon and model), and shows the fallback
     note when there is one.
   - A new `VerdictCard.svelte` under it: the verdict as a coloured pill (ship green, fix amber,
     start over red, unknown grey), the summary, the reasons as a list, the checks with a tick or
     cross. For fix and start over, the "Fix this" action (see On-demand review and "Fix this").
     For unknown, the button is hidden.
   - "Review" in the thread's actions when the thread is finished and has fewer than
     `MAX_REVIEWS` reviews, with a small menu to pick the reviewer (default: the pairing). See
     On-demand review and "Fix this".
   - A thread toggle "Review when it finishes" (calls `PUT /v1/runs/:id/review`).
   - The `review_skipped` note, muted, under the work run's turn.
3. **Task list** (`RunList.svelte`): while a review is queued or running, the status reads
   "In review"; after it, a small verdict icon next to the title.
4. **Project menu**: "Review settings…" opens `ReviewSettings.svelte`: the project's default
   (Off, Auto, or an agent) and the pairing (one select per work agent), saved with
   `PUT /v1/project-settings`.
5. **Pure helpers** in `web/src/lib/sf/review.ts` (no imports, so `node --test` can load it):
   `defaultPairing`, `reviewerFor(workAgent, setting, pairing)`, `verdictLabel`, `verdictTone`,
   `reviewState(summary)`, `reviewButtonLabel`, `canFix`, `fixLabel`; tests in `review.test.ts`.
6. Types in `types.ts`: `ReviewSetting`, `Verdict`, `ReviewState`, the new `Run` and
   `RunSummary` fields.

The Mac app and the MCP server are out of scope for this PR (they ignore the new fields).

## On-demand review and "Fix this"

Two actions a person starts by hand. Neither changes the thread's review setting, and neither
runs unless someone presses it.

### Review button

`POST /v1/runs/:id/review` (above) already starts a review on demand. This section makes it a
first-class button and closes its gaps.

- **Where it shows.** On the thread page, in the header actions (label "Review"; "Review again"
  when the latest work run already has a review). In the pull request section of a thread that has
  a pull request, next to the checks. On each row of the Pull requests page that belongs to a
  thread that can be reviewed. All three call the same endpoint with the thread's root run id.
- **When it is available.** The thread is finished, its latest work run succeeded, and the thread
  has fewer than `MAX_REVIEWS` reviews. It works whatever the project or thread review setting is,
  also when it is off. It can be pressed again after fixes: each press is a new review of the
  latest work run. While a review or a message is queued or running the button is disabled with
  the reason.
- **Reviewer.** Default is the opposite-model pairing (the project's pairing, else the default
  table). A small menu lists the other agents, those not installed on the thread's machine, signed
  out, at a limit or suspended are disabled with the reason, and the work agent is not offered.
  Choosing one sends `{agent, model?, effort?}`.
- **Result.** The review is a run in the same thread, like an automatic one, and its verdict card
  lands on the thread the same way. The inbox and push work as for automatic reviews.
- **Same checks as other run actions.** The server checks, in this order: the caller owns the
  thread (`own_thread`), the run limit (`check_run_limit`), and full access on the work run's
  permission mode for API tokens (`check_full_access`). The token scope is `tasks`. Errors: 404
  (not your thread), 409 (running, no successful work run, cap reached), 402 (the plan's run limit), 400 (bad agent,
  or one not on the machine), 403 (token without full access).

### Fix this

`POST /v1/runs/:id/fix`, scope `tasks`, no body. `:id` is a review run, or any run of the thread
(then the thread's latest review run is used). It queues a follow-up for the agent that did the
work, with the reviewer's findings as the message.

- **What it needs.** The review run succeeded and its stored verdict is `fix` or `start_over`.
  Otherwise 409 ("the review found nothing to fix", or "the review has no verdict").
- **Only on the latest review.** The review must be of the thread's latest work run and no agent
  run of the thread may have been created after it (queued, running or finished: a reply, a fix,
  another review). Runs of other kinds, such as opening a pull request, do not count. Otherwise 409 ("something already ran after this review"). This also makes a double tap
  safe. The check and the insert run under the lock on the thread's root run, as for reviews.
- **Who runs it.** The latest work run's agent, model, effort, permission mode and failover, on
  the same machine and the same worktree and branch (follow-ups are pinned there, with the work
  agent's own session). `created_by` is the caller. `review_of` is null: it is a work run. Checks
  as for the Review button (`own_thread`, `check_run_limit`, `check_full_access`), and errors from
  `create_follow_up` mapped as `follow_up` does (409 no session, 400 agent missing, and so on).
- **The brief.** Built by the server from the stored verdict, never taken from the client:
  - fix: "A review by <Reviewer> found problems with your last change. Fix them, then run the
    checks again.", the summary, one bullet per reason, and the failed checks.
  - start over: "A review by <Reviewer> says this approach should be redone. Start again from the
    task's goal in this same worktree. You may revert your earlier edits first.", then the same.
- **No loops.** Nothing calls "Fix this" except a person. The follow-up is reviewed automatically
  only when the thread's own review setting (resolved at the start, see Turning it on) says so,
  within `MAX_AUTO_REVIEWS`; if that review says fix again, the card shows "Fix this" again and
  waits for the next press. A "Fix this" run never starts another one.
- **Response.** 202 `{id, status}` of the new run.

Web: `VerdictCard.svelte` shows "Fix this" for fix and "Start over" for start over, with the work
agent's icon and name ("Claude Code"), only on the thread's latest review, only for the thread's
owner, and only when nothing is running or queued. The page no longer builds the message itself
(`fixMessage` goes away). After the press the card shows "Sent to Claude Code" and the new run's
turn appears in the thread. "Review" and "Fix this" errors show as a toast with the server's text.

## Review setting in the new task composer, and `/review`

Two more ways to ask for a review. Neither adds a new kind of run.

### Review setting in the new task composer

The new task composer shows a "Review" picker in its toolbar, next to the agent, model and effort
picker (it used to sit inside the options menu; it moves out of it). It reads "Review: Off",
"Review: Auto" or "Review: Codex" and opens a small menu: Off, Auto (with the reviewer the pairing
gives for the chosen agent, "Codex reviews Claude Code"), and each other agent installed and signed
in on the machine the task will run on, with the reason for any that isn't ready. It starts at the
project's setting (Project settings) and changes with the chosen agent: the work agent is never
offered, and a choice that names the work agent falls back to Auto. What it picks is sent as
`review` in `POST /v1/runs`, the same value as the thread's "Review when it finishes" toggle and
stored on the thread's root run, so the two always agree. The picker is hidden when the control
plane doesn't know about review. `POST /v1/runs` already accepts `review`, so the server needs no
change for this.

Briefs are not on this branch, so the briefs queue does not get a review setting here. A brief task
simply uses the project's setting like any other task that doesn't say.

### `/review` in the reply composer

Typing `/review` as the first word of a reply starts the on-demand reviewer on the latest work
instead of sending a message. The text after it is read as:

- `/review`: the default reviewer for the thread's work agent (the pairing).
- `/review codex`: that agent reviews. The word is matched to an agent id or its display name
  ("claude", "codex", "opencode", "antigravity", "claude code"), ignoring case.
- `/review codex focus on the migration`: whatever follows the agent word is the **focus note**.
- `/review focus on the migration`: when the first word isn't an agent, the whole rest is the
  focus note and the reviewer is the default.

The command appears in the composer's command hints (the `/` menu) on any thread that can be
reviewed now, whichever agent the reply goes to, with the line "Review the latest work with
another agent" and the usage `/review [agent] [focus note]`. Pressing send runs it: it calls
`POST /v1/runs/:id/review`, shows the server's error as a toast if there is one, clears the box
only when the review started, and never queues a message to the work agent. When the thread can't
be reviewed now (still running, work failed, cap reached, review not supported) the text is sent
as a normal message and the hint isn't offered.

`POST /v1/runs/:id/review` gains an optional `focus` string in its body: `{agent?, model?, effort?,
focus?}`. It is trimmed, an empty one counts as none, and one over 1000 characters is a 400. It
goes into the reviewer's prompt as its own paragraph after the task and before the instructions
for the verdict: "The person who asked for this review wants you to focus on: <note>. Still check
the criteria, but look hardest there." (`review::prompt` takes `focus: Option<&str>`, and
`review::clean_focus` does the trimming and the limit.) It is only for on-demand reviews: automatic
reviews have no focus. The focus is part of the review run's task, so the thread shows it.

Tests: `prompt` with and without a focus; `clean_focus` (empty, trimmed, too long); the endpoint
accepting a focus and the review run's task containing it; 400 for a note over the limit; web
`parseReviewCommand` cases ("/review", agent only, agent and note, note only, unknown first word,
extra spaces, `/reviewer` is not the command).

## Docs

A "Cross-model review" section in `docs/API.md`: the setting, the endpoints (including `POST /v1/runs/:id/fix`), the events
(`review_started`, `review_verdict`, `review_skipped`), the verdict block, the reasons, the cap.

## Tests

Unit (`review.rs`):
- pairing: each default row; a project override; a setting naming the work agent falls back to
  auto; fallback order skips the work agent and missing or signed-out agents; none left gives a skip.
- `prompt`: names the work agent, says not to edit, commit or push, mentions the success
  criteria, `AGENTS.md`, `brain/taste.md`, the checks and the exact JSON shape.
- `parse_verdict`: last block wins; each verdict; bad JSON, missing block and unknown values give
  `unknown`; reasons and summary are cut.

Integration (`crates/server/tests/api.rs`, with the existing fake worker helpers):
- review off: a finished run queues nothing.
- `review: "auto"` on a Claude run: on finish a Codex follow-up is queued in the thread, pinned to
  the same machine, `review_of` set; the inbox doesn't list the thread until the review finishes,
  then lists it with `review_ship` (or fix, start over) and the verdict is stored.
- the project setting applies when the run has no `review`; `"off"` on the run beats it.
- a review run is never reviewed; the cap stops the fourth automatic review and records `review_skipped`.
- the reviewer missing on the machine falls back to another agent with `review_started.fell_back`;
  no other agent records `review_skipped` and the thread waits as `finished`.
- a person's message queued before the work run finishes: no review.
- `POST /v1/runs/:id/review` on a finished thread with review off; 409 while running; again after
  a first review (re-review) and after a fix; the run limit and a token without full access are refused.
- `POST /v1/runs/:id/fix`: a fix verdict queues a follow-up for the work agent, model and effort, in
  the same thread and on the same machine, whose message lists the reasons; start over says to start
  again; ship, unknown and a failed review give 409; a second press and a press after any later run
  give 409; another org's thread gives 404; a token without full access is refused on a full-access
  thread; with review off the follow-up isn't reviewed, with auto it is, and a fix verdict on that
  review does not queue anything by itself.
- `PUT /v1/runs/:id/review` and `GET/PUT /v1/project-settings`, including validation errors.
- the migration applies on a fresh database (the test harness does this).

Web: `review.test.ts` for the helpers; `pnpm --dir web check` and `build` pass.
