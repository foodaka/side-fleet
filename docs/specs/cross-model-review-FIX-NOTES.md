# Notes: `POST /v1/runs/:id/fix`

## What was built

- `crates/server/src/review_actions.rs`: the route, and `fix_message(reviewer: Agent, verdict:
  &review::Verdict) -> String` with unit tests.
- `crates/server/tests/review_actions.rs`: twelve integration tests for "Fix this" and for
  reviewing again.

How it works: `own_thread`, the run limit, then a transaction that locks the thread's root run,
reads the thread, checks the state, checks full access and inserts the follow-up with
`create_follow_up_tx`. No agent, model, effort or mode is passed, because `create_follow_up_tx`
takes them (and failover) from the latest work run. `review_of` is null and `created_by` is the
caller.

## Request and response

Scope `tasks`. No body; anything sent is ignored. `:id` is a review run, or any run of the thread
(then the thread's latest review is used).

```
POST /v1/runs/7c0e.../fix

202 {"id": "a41b...", "status": "queued"}
```

Errors are `{"error": "<message>"}`, in the order they are checked:

| Status | When | Message |
|---|---|---|
| 401 | no valid key, cookie or token | `missing or invalid ... bearer token` (plain text, from the auth layer) |
| 403 | the token's scope is `read` | `this API token's scope (read) does not allow that` |
| 404 | no such run, or it is in another org | `run not found` |
| 403 | a teammate's thread | `this is @login's task and it runs on their machine; fork it to continue on yours` |
| 402 | the plan's run limit | `N runs can be queued or running at once on the ... plan. ...` |
| 409 | the thread was never reviewed | `this thread has no review yet` |
| 409 | the review is queued, running, failed, stopped or its verdict is `unknown` | `the review has no verdict` |
| 409 | the verdict is `ship` | `the review found nothing to fix` |
| 409 | the review isn't of the latest work run, or an agent run (a reply, a fix, another review) came after it | `something already ran after this review` |
| 403 | a token without `full` on a `bypassPermissions` thread | `full access (bypassPermissions) needs an API token with the full scope; ...` |
| 400 | the machine no longer has the agent, or the model is no longer valid | as `POST /v1/runs/:id/messages` |
| 409 | no session to resume, or too many messages waiting | as `POST /v1/runs/:id/messages` |

## Choices worth a look

- **Run limit is 402, not 409.** The spec lists the run limit under 409, but `check_run_limit`
  answers 402 everywhere else, so this does too. The tests expect 402.
- **No review at all** isn't in the spec. It answers 409 `this thread has no review yet`.
- **Only agent runs block a fix.** A pull request, merge, restore, room merge or file handoff run
  after the review doesn't. If it is still queued or running, the fix waits behind it.
- **Open: the session after such a run.** A pull request run takes the agent of the thread's latest
  run, which after a review is the reviewer (Codex). `db::session_for` stops at the first run of
  another agent, so the fix then starts a new session with a transcript instead of resuming Claude
  Code's. Plain replies have the same problem. Skipping those runs in `session_for` fixes both:
  `.filter(|r| r.kind == "agent" && r.review_of.is_none())`. It is in `db.rs`, so it isn't changed
  here, and the test for a pull request after the review doesn't check the session.
- **"Checks that did not pass"** heads the failed checks in the message, because the review prompt
  tells reviewers to report a check they could not run as `ok: false` too.
- **Room threads** get the room update in `context`, as any reply does.

## For API.md

Paste under "Cross-model review":

```markdown
### Fix this

`POST /v1/runs/:id/fix` (scope `tasks`, no body) sends a review's findings back to the agent that
did the work. `:id` is the review, or any run of the thread (then its latest review). It answers
`202 {id, status}` with the follow-up it queued: a normal message in the same thread, machine and
worktree, with the latest work run's agent, model, effort and permission mode. The control plane
writes the message from the stored verdict.

Only a person starts it. The follow-up is reviewed only if the thread's review setting is on, and
a review that says `fix` again waits for the next press.

| Status | When |
|---|---|
| `409` | the thread has no review, or the review has no verdict or says `ship`; an agent ran in the thread after it (a reply, a fix or another review); or there is no session to resume |
| `403` | a teammate's thread, or an API token without the `full` scope on a full-access (`bypassPermissions`) thread |
| `402` | the plan's limit on runs at once |
| `400` | the thread's machine no longer has the agent |
| `404` | no such run in this org |
```

Server round done.

Review round done.
