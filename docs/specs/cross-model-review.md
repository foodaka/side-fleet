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
3. On any finished thread, review or not, I can press "Review now".
4. The review reads my task's own success criteria, runs the repo's checks, and reads
   `brain/taste.md` or `AGENTS.md` when they exist. Its verdict is one of ship, fix or start over,
   with reasons I can read on the phone.
5. When the verdict is fix, one tap sends the reasons back to the agent that did the work.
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
- Nothing is ever sent back to the work agent automatically. "Send to Claude Code" is a button.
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
     cross. For fix and start over, a button "Send to <work agent>" that posts a follow-up with
     the work agent and a message listing the reasons ("A review by Codex found these. Fix them,
     then run the checks again: ..."). For unknown, the button is hidden.
   - "Review now" in the thread's actions when the thread is finished and has fewer than
     `MAX_REVIEWS` reviews, with a small menu to pick the reviewer (default: the pairing).
   - A thread toggle "Review when it finishes" (calls `PUT /v1/runs/:id/review`).
   - The `review_skipped` note, muted, under the work run's turn.
3. **Task list** (`RunList.svelte`): while a review is queued or running, the status reads
   "In review"; after it, a small verdict icon next to the title.
4. **Project menu**: "Review settings…" opens `ReviewSettings.svelte`: the project's default
   (Off, Auto, or an agent) and the pairing (one select per work agent), saved with
   `PUT /v1/project-settings`.
5. **Pure helpers** in `web/src/lib/sf/review.ts` (no imports, so `node --test` can load it):
   `defaultPairing`, `reviewerFor(workAgent, setting, pairing)`, `verdictLabel`, `verdictTone`,
   `fixMessage(verdict, reviewerName)`, `reviewState(summary)`; tests in `review.test.ts`.
6. Types in `types.ts`: `ReviewSetting`, `Verdict`, `ReviewState`, the new `Run` and
   `RunSummary` fields.

The Mac app and the MCP server are out of scope for this PR (they ignore the new fields).

## Docs

A "Cross-model review" section in `docs/API.md`: the setting, the endpoints, the events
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
- `POST /v1/runs/:id/review` on a finished thread with review off; 409 while running.
- `PUT /v1/runs/:id/review` and `GET/PUT /v1/project-settings`, including validation errors.
- the migration applies on a fresh database (the test harness does this).

Web: `review.test.ts` for the helpers; `pnpm --dir web check` and `build` pass.
