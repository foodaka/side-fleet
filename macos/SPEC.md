# Sidefleet for Mac: spec

Status: built through phase 5 and compiled on GitHub's Mac runners; not yet used by hand against a
real control plane. See "Where this stands" below.
Evaluated against `main` at `5e168bb` on 2026-11-07, and brought level with the page at `fd75ee9` on 2026-11-10.

A native macOS app, written in Swift and SwiftUI, that does what the web page does and adds what
only a desktop app can: real notifications, a menu bar presence, a Dock badge, windows, keyboard
control. It talks to the same control plane with the same API. The web app stays: it is still how
you reach Sidefleet from a phone, and `sidefleet serve` still embeds it.

## Where this stands

| Part | State |
|---|---|
| `SidefleetKit`: API, streams, reducer, diffs, markdown, stores, demo | Builds under Swift 6 strict concurrency on Linux. 69 tests pass, 10 of them against a real `sidefleet serve`, and the diff and format code is held to the web code's real output. |
| `Sidefleet`: every screen in section 7, plus Rooms, Team, Chat apps and invites, menu bar, notifications, keyboard, sign-in | Compiles on macOS 15 runners and runs in demo mode there. **Not yet run by hand** against a real control plane. |
| App icon | Rendered and checked by eye. |
| Packaging, CI, demo-mode screenshots | Run on every push: the workflow uploads the app and a screenshot of each screen in light and dark. |

Question 1 was answered yes. Questions 3 and 4 are still open; the code assumes the recommendation for each.

Changes from the plan below: the stores moved into `SidefleetKit`, so far more of the app's logic is
tested. The app target stays in Swift 5 language mode for now, since strict concurrency errors can't
be seen from Linux. A third group of tests holds the Swift port to the web code's actual output.

## 1. Needs your call

These change the plan. Everything else is decided in section 3.

| # | Question | Recommendation |
|---|---|---|
| 1 | **May I push a branch so GitHub's macOS runners can build it?** This box is Linux, and SwiftUI only compiles on a Mac. Your MacBook is offline. Without a Mac build, the UI code is unproven and nobody has seen it rendered. The repo is public, so the code becomes public when pushed. | Yes. A `sidefleet/` branch runs `.github/workflows/macos.yml`, which builds, launches demo mode and uploads screenshots. It is the only way I can look at pixels and iterate on them. Or run `scripts/bundle.sh` on your Mac and send me the errors. |
| 2 | **Client only, or also the worker?** "This" could mean the page, or the whole product including running tasks on the Mac. | Client only. `sidefleet` already runs as a launchd service, and wrapping a Rust worker in the app adds a lot for little. The app can show whether this Mac is on the fleet and hand you the connect command. |
| 3 | **How do hosted users sign in?** The server sets an httpOnly cookie after GitHub OAuth and redirects to `/`, which a system browser can't hand back to an app. Option A: an embedded `WKWebView` sheet, reading the cookie from its store. Option B: a small server change, a one-time code redirect to `sidefleet://`. | A for now: no server change, and it works against every control plane already running. Password managers and passkeys are weaker in an embedded view, so B is the better long-term flow. |
| 4 | **Do you have an Apple Developer account?** Without Developer ID signing and notarization, downloads trip Gatekeeper, and Keychain re-prompts after every rebuild. | Tell me which. The build works either way; only distribution changes. Until then it's "build it yourself" or an ad-hoc-signed zip. |

## 2. What the evaluation found

**The architecture suits a native client.** `web/` is a thin client with no business logic the
server doesn't also enforce. It polls and streams; the control plane decides. Nothing about tasks,
agents or git happens in the client, so no server change is needed for a full client, apart from
question 3 if you choose B.

```
 Sidefleet.app ──HTTP/SSE──▶ sidefleet serve  ◀── outbound ── sidefleet run (workers)
 (new)                       (unchanged)                       (unchanged)
```

**Size of the port.** The client code that matters is about 9,800 lines of Svelte and TypeScript
in `web/src/lib/sf` and `web/src/routes`; the rest of the 13,245 lines is generic UI kit. Rough
estimate for Swift, leaving Rooms, Team and Chat apps for later: 3,000 lines of non-UI code and
8,000 of UI.

**What ports directly (logic to translate, with tests):**

| Web source | What it holds |
|---|---|
| `lib/sf/thread.svelte.ts` | The event reducer: `apply()` turns each stream event into a turn's items. The heart of the client. |
| `lib/sf/format.ts` | Agents, models, efforts, permissions, every time and number format |
| `lib/sf/state.svelte.ts` | Polling, derived fleet state, archive, snooze and pin with rollback, org switching |
| `lib/sf/diff/parse.ts` | Patch parsing, word-level marks, split rows, whitespace hiding, diffstat blocks |
| `lib/sf/snooze.ts`, `prefs.svelte.ts`, `seen.svelte.ts`, `telemetry.svelte.ts` | Presets, send-key rules, unread marks, CPU history and fleet events |
| `lib/sf/projects.svelte.ts`, `RunList.svelte`'s `projectGroups` | Project icons (defaults, optimistic save), grouping By project, folded, show-all and hidden groups (`ProjectsStore`, `ProjectGroup`) |

**What has no direct equivalent and needs real work:**

- **Markdown while it streams.** The page uses Streamdown. SwiftUI's built-in markdown only does
  inline styles, so headings, lists, tables and code blocks need a block renderer.
- **Syntax highlighting in diffs.** The page uses Shiki, which is JavaScript. See section 3.
- **Text input.** `TextEditor` can't do this job: send-key rules need to respect IME composition,
  and pasting a screenshot has to attach it. It needs an `NSTextView` wrapper.
- **Long scrolling views.** Stick-to-bottom in a lazy stack is a known weak spot in SwiftUI, and
  it's the most-used behaviour in the app.

**Things the code does that the Swift client must not get wrong:**

- `assistant_live` frames have **no id** and aren't stored (`routes.rs:1030`). They must not move
  the resume position, and the next `assistant_text` replaces them.
- Frames are named after the event kind, so a run's `error` event and the stream's own error both
  arrive as `event: error`. The stream's own isn't JSON (`sse.ts`).
- Old control planes omit fields (`mine`, `guest`, `slots`, `system`) and new ones may add reasons
  and kinds. Decoding has to tolerate both; a strict `Codable` would break the whole list on one
  unknown value.
- Plain-HTTP control planes are normal: `attach.svelte.ts` notes they're "often reached over plain
  http (a Tailscale address)". App Transport Security blocks that by default.
- Rules from recent fixes that live only in the client's conditionals, such as who may update a
  machine (#75) and who may stop, restore, approve or open a PR on a teammate's task. Section 7
  lists them.

**API tokens can't drive this app.** `scope_allows` (`auth.rs:143`) gives `sfa_` tokens no access
to the inbox, `/v1/me/prefs`, `/v1/me/machines`, `PUT /v1/repos`, enrollments or `/v1/setup`. So
sign-in is the same two ways as the page: developer key or GitHub session.

**Small drift found in `docs/API.md`** (not fixed as part of this): it lists only full Claude model
ids, while the server takes aliases (`crates/core/src/agent.rs:28`). It also omits `/v1/runs/:id/pr`,
`/archive`, `/v1/repos`, `/v1/me/prefs`, `/v1/me/machines` and `/v1/workers/:id/update`.

**The ongoing cost.** There will be two clients. Each new web feature needs a Swift port or a
deliberate decision not to, and the model and effort tables in `format.ts` have to be bumped in
both places.

## 3. Decisions made

Say if you disagree with any of these.

| Topic | Decision | Why |
|---|---|---|
| Platform | macOS 14 and later, SwiftUI with AppKit where SwiftUI falls short | `@Observable` needs 14. Standard controls pick up the current system look on newer macOS by themselves. |
| Not a web clone | Native structure and controls, Sidefleet's colours and restraint | A wrapped-looking app is the failure to avoid. See section 8. |
| Project form | Swift Package in `macos/`, plus a script that assembles `Sidefleet.app` | Reviewable as text, buildable from the command line and CI. No `.xcodeproj` to merge. Xcode still opens the package. |
| Structure | `SidefleetKit` (Foundation only) and `Sidefleet` (UI) | All logic can be compiled and tested on Linux, which is what I have here. |
| Dependencies | One: Apple's `swift-markdown` for block parsing | Everything else is the system. Fewer things to keep updated. |
| Syntax highlighting | A small tokenizer in Swift for the top languages (TS/JS, Rust, Python, Go, Swift, shell, JSON, YAML, CSS/HTML, SQL), GitHub's light and dark colours, plain text otherwise | Tree-sitter is heavy, and running Shiki in JavaScriptCore is a web view by another name. It will be less exact than Shiki on hard cases. |
| Notifications | Local notifications driven by the inbox stream | Server push accepts browser push services only, and APNs needs a developer account and server work. So they fire only while the app runs, which is why the app keeps running in the menu bar. |
| One control plane at a time | Switch by signing out | Same as the page. Multiple accounts can come later. |
| Rooms, Team, Chat apps | Native, as of 2026-11-10 | Asked for: the app should do what the page does. |

### Non-goals

iOS or iPadOS, Windows or Linux desktop, running a worker or control plane inside the app, APNs,
widgets, Shortcuts, Spotlight, offline editing, and any server change (unless you pick 3B).

## 4. Architecture

```
macos/
  Package.swift
  Sources/
    SidefleetKit/          no UI; builds on macOS and Linux
      API/                 Client, Endpoints, Auth, SSEParser, EventStream
      Models/              Run, RunSummary, RunEvent, Worker, Inbox, Me, JSONValue, lenient decoding
      Thread/              Turn, Item, reducer (port of apply()), tool-group summaries
      Diff/                parser, word diff, split rows, stat blocks
      Markdown/            markdown -> block model
      Highlight/           tokenizer
      Format/              times, models, efforts, permissions, repo labels, snooze, SVG paths
      Stores/              Fleet, Thread, Inbox, Prefs, Seen, Toasts, the composer models
      Demo/                a pretend control plane, for demo mode, screenshots and tests
    Sidefleet/             SwiftUI app; macOS only
      App/                 scenes, commands, menu bar, notifications, deep links, session, Keychain
      Design/              tokens, status dot and pill, pills, gauges, logo, agent icons
      Sidebar/ Composer/ Thread/ Review/ Machines/ Overview/ Settings/ SignIn/
  Tests/SidefleetKitTests/
  Resources/               Info.plist, entitlements, icon sources
  scripts/bundle.sh        builds and assembles Sidefleet.app
```

- **Concurrency:** Swift 6 language mode. `Client` is an actor, stores are `@MainActor @Observable`.
- **One `FleetStore`** owns what `state.svelte.ts` owns. A `ThreadStore` per open thread owns its
  streams and is dropped when the thread closes, like `Thread.dispose()`.
- **Time labels:** the page ticks a global `now` every second. In SwiftUI that would re-render every
  row, so each time label sits in its own `TimelineView`.
- **Live text:** `assistant_live` can arrive quickly. Coalesce to at most 10 updates a second and
  re-parse markdown at that rate, not per frame.

## 5. Control plane contract

**Auth.** Every request sends one of:
- `Authorization: Bearer <developer key>`, and no org header.
- `Cookie: sf_session=<value>` and `X-Sidefleet-Org: <id>` once an org is chosen. Cookie handling on
  the session is off and the header is set by hand, so nothing is shared with a web view.

Credentials live in the Keychain. On a redirect to another origin the client doesn't forward them.
`401` goes to sign-in. `403` on a remembered org falls back to the first org, as `refresh()` does.

**Polling, every 5 s while the app is active, 30 s when it's in the background:**
`/v1/me`, `/v1/workers`, `/v1/runs?limit=100`, `/v1/repos`, `/v1/enrollments`, `/v1/me/machines`;
`/v1/setup` until loaded; `/v1/orgs/:org/members` and `/v1/project-icons` about once a minute (icons reset on an org switch). Refresh at once on wake,
on activation and when a followed run ends.

**Streams** use a dedicated `URLSession` with long timeouts and a raised per-host connection limit,
because each live run holds one open and several windows could otherwise starve normal requests.

| Stream | Rules |
|---|---|
| `GET /v1/runs/:id/thread/events` | All stored events for every run in the thread, fetched alongside `/thread` so turns build off-screen without flashing intermediate statuses. Falls back to per-run SSE replay on `404`. |
| `GET /v1/runs/:id/events` | Send `Last-Event-ID`, starting at `-1` (or the last `seq` already loaded from `/thread/events`). `id:` is the seq; only update it from frames that have one. Ends on `event: end`. Retry after 1.5 s and show "reconnecting…". |
| `GET /v1/inbox/events` | `event: inbox` with the full `{items}`. Stop on `401`. Retry after 3 s. |

Ignore comment keep-alives. Reconnect on `NSWorkspace.didWakeNotification`, since a sleeping laptop
is the normal case here.

**Actions**

| Action | Call |
|---|---|
| New task | `POST /v1/runs` `{task, agent, model, effort?, repo, permission_mode, isolation, worker_id?, failover, images, start_at?}` |
| Reply, or switch agent | `POST /v1/runs/:root/messages` `{task, agent?, model?, effort?, permission_mode?, images?}`. Absent `effort` keeps it, `""` is the agent's default. |
| Skills after `/` | `GET /v1/workers/:id/commands?repo=` the target machine's Claude Code skills and commands, the repo's own first. Only for its owner. |
| Stop all | `POST /v1/runs/:id/stop` for every non-terminal run, newest first, so nothing queued starts |
| Send now | Stop only the running one |
| Start now, cancel scheduled | `POST /start-now`, `POST /stop` |
| Restore, fork, open PR | `POST /restore`, `POST /fork`, `POST /:root/pr` with an optional body `{title?, body?, write?, draft?, exclude?: [path]}`: no title has the agent write it; `exclude` leaves files out of the commit. A 409 says to update the machine when it can't (`capabilities.can_manage_prs`) |
| Merge PR | `POST /:root/pr/merge {method: squash \| merge \| rebase}` queues a `merge` run on the thread's machine; it ends with a `merged` event `{url, number, method, left_behind}` |
| Pull requests screen | `GET /v1/pull-requests` → `{machines: [{id, name, online, can_list, fetched_at, error, looking}], prs: [{url, number, repo, title, state, draft, additions, deletions, head, base, created_at, updated_at, review, checks, machine, thread: {id, task} \| null}]}`. `POST /v1/pull-requests/refresh` asks your machines to look again (on open, every two minutes while it's open, and Refresh) |
| Usage screen | `GET /v1/usage?days=1\|7\|30\|90&machine=&agent=&repo=` → `{days, resolution, since, until, totals, agents, models, series, model_series, repos, machines, filters, limits, price_overrides}`. `PUT /v1/usage/prices {model, input_per_m, output_per_m, cache_read_m?, cache_write_m?}` sets a custom org rate override; `DELETE /v1/usage/prices?model=` clears one or all overrides |
| Benchmarks screen | `POST /v1/benchmarks {repo, task, targets: [{agent, model, effort?}], reviewer?, permission_mode?, worker_id?}` creates a new-task benchmark racing 2–6 models (201). `POST /v1/runs/:id/replay {targets: [{agent, model, effort?}], reviewer?, worker_id?}` replays a finished task against 1–6 models → `BenchmarkDetail` (201). `GET /v1/benchmarks?repo=&limit=` lists benchmarks; `GET /v1/benchmarks/:id` returns one benchmark's side-by-side scorecard; `DELETE /v1/benchmarks/:id` removes the benchmark record. `GET /v1/export/trajectories?format=trajectories\|preferences&benchmark_id=&repo=&run_id=` streams redacted JSONL |
| Check a PR now | `POST /:root/pr/check`: the machine looks at the open PR on its next heartbeat (409 with none open). The thread asks once when it opens. A run's `pr` carries `title`, `base`, `draft`, `review` (`approved`, `changes_requested`, `review_required`), `conflicts` and `checks {passed, failed, pending, failing: [{name, url?}]}` when the machine reports them |
| Approve, deny | `POST /approvals/:id/approve`, `/deny` |
| Always allow (a policy's hold) | `POST /v1/approvals/:id/always {scope: repo \| agent}` → `{approval, policy}`: approves once and adds a narrow `allow` policy for exactly this action in the repo, or for the agent |
| Safety level | `GET /v1/control/mode` → `{mode: off \| watch \| balanced \| strict, chosen, chosen_at, edited, decisions, pending_approvals}`, read with the fleet (a `404` from an older control plane means `off`); `PUT /v1/control/mode {mode}` (org owners) answers the same plus `skipped`, the hand-edited policies the preset left alone. The new-task box says what the mode lets a task do, with Change. First run: "How careful should agents be?" (Watch only, recommended and preselected; Balanced; Strict, each with what it does to `pnpm test`, `psql "$PROD_DB"` and `git push origin main`), shown once to an org owner when `chosen` is false, a machine is online and the org has no tasks yet; Continue sends `PUT` |
| Signed-out agents | Each machine's `capabilities.signed_out` lists `{agent, since, message}` for an agent whose sign-in expired; `can_sign_in` says its Sidefleet can sign agents in from the app. A task it couldn't start goes back in the queue with a `status` event `{status: queued, reason: "signed out", agent, worker_id, machine, message, elsewhere, note}` and an inbox item with `reason: signed_out` and `sign_in {worker_id, machine, agent}`. Machines shows a banner per signed-out agent ("Claude Code on <machine> is signed out, so <machine> takes no Claude Code tasks until it's signed in again.", with the command once, under the buttons), the thread shows the `note`, and its row in Needs you gets a button; each has "Sign in to <agent> on <machine>" (the machine's owner, or an org owner on a machine nobody owns; never opencode) and the manual command with Copy. The new-task box doesn't offer an agent signed out on every machine with the repo and says why |
| Sign in from the app | `POST /v1/workers/:id/sign-in {agent, mode?}` → the sign-in; `GET /v1/sign-ins/:id` every second → `{state: waiting \| starting \| link \| needs_code \| working \| done \| failed, mode, link, user_code, message, resumed, signed_in?, manual}`; `POST /v1/sign-ins/:id/code {code}`; `POST /v1/sign-ins/:id/cancel`. The sheet opens the link in the browser once (and offers to open it again), shows a `user_code` to type there, asks for the code the sign-in page shows when `needs_code`, and ends on "<agent> on <machine> is signed in again · N tasks resumed" or the reason it failed, with Try again. The link and code are dropped as soon as it ends |
| Claude Code's one-year sign-in | `capabilities.can_keep_signed_in` says the machine's Sidefleet can keep a `claude setup-token` token in its `worker.env`; `capabilities.claude_token {saved_at?, by?, removable}` says it runs Claude Code with one (never the token itself). `mode: long_lived` makes one (the same link and code steps; 409 on a machine that can't keep one, 400 for another agent) and `mode: sign_out` takes it off, ending with `signed_in` saying whether Claude Code still has its own sign-in. Both sheets say what they do and wait for "Continue to sign in" or "Remove from <machine>" first; removing it never claims to cancel the token, which stays valid until it expires. The banner adds "Stay signed in for a year", and says the one-year sign-in stopped working (no manual command) when that's the cause. A machine's card shows "Claude Code signed in for a year", by whom and until when, with Remove; one that could keep one offers "Keep Claude Code signed in for a year" |
| What watch mode saw | `GET /v1/control/insight` → `{mode, since, tasks, checked, would_need_approval, would_deny, items: [{outcome, command, tool, task, run_id, policy}]}`, read with the fleet in watch mode. Overview shows "What your policies saw" once `checked >= 3`: the counts, each call that would have been held or blocked with its task and rule (Open task), Turn on Balanced, Review the rules (the web Policies page) and Keep watching (hidden for the org, remembered on this Mac) |
| Control plane pages | Native (`Sidefleet/ControlPlane/`, state in `ControlStore`). Sidebar: one Control plane row (after Machines, with the pending approvals in amber, else the safety level as a chip). While the mode is `off` it opens an explainer with Turn on for owners; otherwise every page has the tabs Dashboard, Agents (count), Activity, Approvals (pending badge), Policies and Audit log |
| Agents | `GET /v1/agents`, `POST /v1/agents {name, description, kind, provider, model, runtime, host, environment, team, risk}` → `{agent, key}` (key shown once), `GET /v1/agents/:id` → `{agent, permissions, policies, incidents}`, `PATCH /v1/agents/:id`, `POST /v1/agents/:id/claim`, `POST /v1/agents/:id/suspend {reason, revoke_credentials, cancel_running}` → `{agent, incident}` (`incident.not_stopped` says what couldn't be stopped), `POST /v1/agents/:id/reactivate`, `POST /v1/agents/:id/key` → `{key}`. Agent page: Overview, Permissions & policies, Activity, Audit history, incident history; Suspend and Reactivate for org owners |
| Activity | `GET /v1/activity?agent&owner&team&type&outcome&since&limit` → `{events, counts}`; filters for agent, event type and date range, outcome pills (the watch outcomes `would_*` once there are any) |
| Approvals | `GET /v1/approvals?status=pending\|resolved` → `{approvals, counts}`; `POST /v1/approvals/:id/approve\|reject`, and `/always {scope}` for a policy's hold. Pending cards with the command, its digest, task, repo and branch, tool and the rule; buttons only when `can_decide` |
| Policies | `GET/POST /v1/policies`, `PATCH/DELETE /v1/policies/:id`, `POST /v1/policy/evaluate {agent_id?, tool, action}`; the safety level (Off, Watch only, Balanced, Strict) on top, the list with active switches, an editor (scope org, team, agent or repo; tools one per line; guidance), and "Try an action". Changes need an org owner |
| Audit log | `GET /v1/audit?q&agent&before&limit` → `{records, total}`, `GET /v1/audit/verify` → `{intact, records, broken_at, verified_at}`, `GET /v1/audit/export?format=csv\|jsonl` (saved where you pick); the integrity strip, search, the table and an Investigate panel |
| Dashboard | `GET /v1/control/summary`: agent counts, pending approvals, governed share, decisions over the last 24 hours, plus what needs attention (pending approvals, unowned and suspended agents) and recent policy events |
| First task | Under "What should we run?" on an org's first task: the step strip (Signed in, the machine, the safety level, First task), "Repos you committed to this month" from the machines' `capabilities.repos[].last_commit_at` (the newest is picked; Change opens the repo picker), and ideas about the picked repo plus "See a policy at work" while policies are on |
| Pages an agent showed | `GET /v1/pages/:id` → the page's HTML as `text/plain` (never served as HTML). A `show_html` tool result carries `page {id, title, bytes}`; the thread shows it under the tool call (and under a folded group), as tall as the page up to 560 pt, with Open for a sheet at Desktop, Tablet (820) or Phone (390) width |
| Archive, snooze | `POST /archive {archived}`, `POST /snooze {until}`, optimistic with rollback and Undo |
| Pin | `POST /pin {pinned}`, optimistic with rollback; the list puts pinned threads first |
| Rename a thread | `PUT /:id/title {title}` → the thread's first run. One line of 1 to 80 characters once spaces are collapsed (400 otherwise); the thread's owner or an org owner. The new title shows at once in the list and the open thread |
| Regenerate a title | `POST /:id/title/regenerate` → `202 {id, state: waiting \| working \| done \| failed, title, message}`: the thread's agent (its latest, else its first, if Claude Code or Codex) names it again on the machine it ran on, from its messages. Only the thread's owner; 400 for other agents, 409 when that machine is gone, offline or too old (`capabilities.can_write_titles`). Asking again while one is going returns that one. `GET /:id/title/regenerate` every 1.5 s until `done` or `failed`, giving up after 4 minutes; a 404 there means the control plane restarted and forgot it. The title pulses meanwhile; a failure says why in a toast |
| Inbox | `POST /v1/inbox/:id/dismiss`, `POST /v1/inbox/dismiss-all` |
| Machines | `POST /v1/workers/:id/update`, `DELETE /v1/workers/:id`, `POST /v1/enrollments/lookup`, `/approve`, `/deny` |
| Repos | `PUT /v1/repos {added}` |
| New project | `POST /v1/workers/:id/new-repos {name, url?}` → `202 {id, name}`: the machine (its owner only, and only when `capabilities.new_repos_root` is set) starts an empty repo with a README and a first commit, or clones `url`, into that folder. Poll `GET /v1/new-repos/:id` → `{status: pending \| running \| done \| failed, repo, path, error, warning}`; when done, start a task in `repo` |
| Project icons | `GET /v1/project-icons` `[{repo, kind, value, updated_at}]`; `PUT /v1/project-icons {repo, icon: {kind, value} \| null}` answers the same list. `kind` is `emoji`, `letter` (value `#rrggbb`) or `image` (a PNG `data:` URL, cropped square to 64 px, at most 48 KB). Optimistic with rollback |
| Worker tokens | `GET`/`POST`/`DELETE /v1/orgs/:org/tokens` |
| Prefs | `GET`/`PUT /v1/me/prefs`, synced keys only: `permission`, `roomPermission`, `workspace`, `sendKey`, `confirmStop`, `snoozePresets` |
| Sign-in discovery | `GET /v1/auth` `{github, dev_key, hosted}` |

**Errors.** Non-2xx bodies carry `{error}`; show that text. `402` is a plan limit, `409` a state
conflict, `410` an expired approval. `204` and an empty `202` have no body.

**Decoding.** Payloads are free-form, so `RunEvent.payload` is a `JSONValue` enum. Unknown statuses,
reasons and kinds decode to `.other(String)` and display their label. Timestamps come from Rust's
`DateTime<Utc>`, usually with more fractional digits than the standard formatter reliably parses, so
they get a dedicated parser, tested against real server output.

**Images.** `GET /v1/images/:id` needs auth, so `AsyncImage` can't be used. A small loader caches
them; they never change. Limits for attaching: 8 images, 10 MB each, 40 MB per message; PNG, JPEG,
GIF or WebP. Clipboard TIFF becomes PNG, and HEIC from an iPhone becomes JPEG (the page rejects
HEIC; here it just works).

**Pages.** A page runs in a `WKWebView` with a non-persistent data store, loaded with
`loadHTMLString(_, baseURL: nil)` after `PageHTML.framed` puts the content security policy first
(no fetch, XHR, WebSocket, forms or frames). Only `about:` navigations load, so links and
`window.open` go nowhere. Pages are fetched once and kept: they never change.

## 6. Thread model

Port `apply()` from `thread.svelte.ts` kind by kind, including the wording of its notes. Tests replay
event sequences recorded from a real control plane and assert the resulting turns.

| Event | Effect on the turn |
|---|---|
| `status` | Run status and times. `moved_to` adds a note and follows the new run. Finishing cancels pending approvals and clears live text. |
| `workspace`, `started`, `agent_init`, `checkpoint`, `snapshot` | Branch or note, command, session and model, checkpoint sha, restore points |
| `assistant_thinking`, `assistant_live`, `assistant_text` | Activity line; live text; a text item that replaces the live text |
| `tool_use`, `tool_result` | Tool item, matched by `tool_use_id`, with output, error flag, truncation, images, and the `page` a `show_html` call showed |
| `approval_requested`, `approval_decided` | Approval item and its outcome. A policy's hold (`kind: "policy"`) carries `policy {id, name}`, `digest`, `command` and `guidance`: the card says which rule held it and what to do, with Approve once, Always allow in this repo, Always allow for this agent and Deny |
| `policy_denied`, `policy_noted` | A call a policy blocked, with the rule and what to do instead; in watch mode, a quiet line with what Balanced would have done |
| `result` | Duration, turns, cost or tokens, context fill |
| `diff` | `{turn, total}` |
| `title` | The thread's topic, `{title}`, kept on its first run |
| `restored`, `pull_request`, `error`, `omitted`, `stderr` | Notes, with a link for the PR; stderr groups into a log |

Replay finished runs in order and follow live ones side by side, as `Thread.load()` does. Consecutive
tools fold into one line ("Ran 2 commands, read a file") using the table in `ToolGroup.svelte`.
Failed tools open by themselves.

## 7. Screens

Copy is carried over word for word: the page's voice is part of the product. Sizes are in points
and match the page's rendered sizes unless noted.

**Window.** `NavigationSplitView`: a 266 pt sidebar, collapsible, and a detail column. Default window
1280×820, minimum 900×600. Lost contact shows the page's amber banner at the top of the detail:
"Lost contact with the control plane. Retrying every few seconds; what you see may be out of date."

**Sign-in** (`SignIn.svelte`). Asks for the control plane URL first (new, since the page knows its
own origin), defaulting to the hosted one, then calls `/v1/auth`. Offers GitHub and/or a developer
key accordingly. Warns if plain HTTP is going to a public address. Animated logo while connecting.

**Sidebar** (`Sidebar.svelte`, `RunList.svelte`, `AccountMenu.svelte`). Logo and name, New task,
search, then the list: Needs you, and "Tasks" with a view menu ("Mine · By project") over the rest.
At the foot, the pages (Overview, Pull requests, Rooms, Machines with `● 2/3` and an update icon,
Control plane) and the account menu: org and login, and in its menu the org switch, Team, Chat apps,
Settings, machines, New project, repos, appearance, feedback and sign out.
- Each task is in one place: Needs you, else Pinned (in the order they were pinned), else Running (with
  a count), else Scheduled (soonest first), Today, Yesterday, Previous 7 days and Older. Then collapsed
  Snoozed and Archived. Archived loads on first open.
- Needs you is the inbox, yours whichever of Mine and Team is chosen: an agent waiting for an answer,
  then one that's stuck, then finished work, newest first; five, then "Show N more". Its amber count
  includes "can update"; with none it says "Nothing right now". A row shows why in the reason's colour,
  the project and how long it has waited; a signed-out agent's has "Sign in to <agent>", with the machine in its tooltip. Opening a task
  marks it seen, but its row stays until you go elsewhere, unless you reply, snooze or archive. The ⋯
  beside the heading has Clear All and Notify Me; a row's menu has Clear from Needs You, except on one
  waiting for an approval.
- Running sorts: waiting on you, running, queued.
- Row: status dot, title, then a detail line, with a fork mark on forked threads and machines by name. Running rows show machine and duration (the
  project in place of the machine when it's from another repo, or By project), "Waiting on
  you · 2 tool calls" or "Waiting for a machine"; scheduled ones "Scheduled · Tue 07:00". Others show repo (only if
  it isn't the most common one), machine (only if there are several), model and agent icon.
- Markers: a coloured dot when waiting on you, an ink dot when unread and finished, PR number and
  icon when there is one. Finished and read runs dim their dot.
- Context menu in place of the hover ⋯: Fork, Rename… (your thread, or any as an org owner) and Regenerate Title
  (your thread, with Claude Code or Codex; "Regenerating…" while it goes), Pin to Top or Unpin, Snooze with presets and
  wake times, Pick a date and time, Archive or Unarchive, Open in New Window. The thread's header has the same two
  title items in a ⋯ beside its title.
- Mine and Team switch when the org has several members. The choice sticks.
- By time or By project (`projects.svelte.ts`), remembered on this Mac. By project keeps Pinned and Running on top
  (their rows show the project's icon and name), then a group per repo: chevron, 18 pt icon, bold name, an
  orange count waiting on you and a violet count running; folded with neither, a dot if something is
  new, else how long ago. Groups go by latest activity, and stay when all their tasks are listed above
  ("Its tasks are listed above"); inside, the latest first and scheduled ones last, 5 rows then "Show N more" (the
  open thread always shows, even folded). Group menu (right-click or ⋯): Set Icon…, New
  Task in … (only when one of your online machines has the repo; the composer offers it even if it isn't
  one of your chosen repos), Fold or Unfold, Hide from the List; "Show N hidden projects" at the foot.
  Folded, show-all and hidden groups are remembered on this Mac.
- Project icons are the org's: an emoji, the first letter on one of nine colours, or a small picture.
  Without one, the letter on `TILE_COLORS[hash(repo) % 9]`, the page's hash. The icon picker is a sheet
  with Emoji, Letter and Image tabs, Reset to Default and Save. By time, rows from another repo show its
  icon before the repo; so do the composer's repo menu and pill.
- Search covers title, repo and machine, plus archived once loaded.

**New task** (`routes/+page.svelte`). "What should we run?" centred, 672 pt column, about 14% from the top.
- Growing text box up to 55% of the window height. Placeholder and character count (over 2,000) as on the page.
- Pills: agent and model picker, effort, repo, options (machine, permissions, workspace, "Move if
  it drops"), start later, attach, send. The options control is an icon at its defaults and names
  what differs when changed.
- Usually nothing under the box. Lines appear there for what's in the way (no machine has the agent, it's
  signed out or suspended) and what you chose for this task (a later start, failover).
- "Runs with Claude Code on hetzner-vps with full access, on a new branch so your checkout stays
  untouched." and the safety level show until you've run a task of your own. The sentence also shows when
  the task works directly in the checkout, or the machine may fail it.
- A chip when one machine is the target and its memory (90% used) or disk (under 10 GB free) is nearly full.
- While the message is just `/` and a word (Claude Code only), a menu below the box lists the target
  machine's skills and slash commands (`SlashMenu.svelte`). Arrows move, Return or Tab fills in
  `/name `, Escape closes it. The reply box has the same menu, above it.
- Remembered per agent: model and effort. Remembered: agent, repo, machine. Not remembered: failover,
  start time. Permission and workspace start from Settings each time.
- Selection stays valid as machines come and go; if no machine with the repo has the agent, switch
  agent without remembering it.
- First-run steps and example tasks when there are no runs. "Put your first machine to work" and
  "Your machines are offline" replace the box when appropriate.

**Thread** (`routes/runs/[id]/+page.svelte`, `TurnView.svelte`). Header: title (up to 3 lines), status
pill with a live duration, owner when several members, room, machine with dot, repo, branch with copy,
PR state, message count, forked-from link, changes button.
- Turn: user bubble in ink, right-aligned, except the first message (the title is the first message).
  Attached images. A line of meta. "Started on … with …", which expands to the exact command.
- Items: markdown, tool groups, approval cards, notes, stderr log.
- Activity line with a breathing dot and shimmer: "Thinking", "Ran…", "Waiting for you to approve".
- End of turn: changes card, stats ("431.0s  18 turns  $1.1200"), Restore to before (asks for a
  second click within 4 s), Fork from here.
- The header shows the thread's topic (`title`, written by its agent when the task starts; the first line of the
  message until then). The first message opens the conversation in full, folded to 8 lines when long.
- Queued messages show "Send now" and "Cancel". Scheduled tasks show "Start now" and "Cancel".
- End of thread: the dashed note about the branch, with Open pull request or Push changes.
- Stays pinned to the bottom unless you scroll up; a button returns you. Opening a follow-up's id
  lands on its root.

**Reply composer.** Agent, model, effort, "Same permissions", hint line, context ring, attach, send.
- While running with an empty box, Stop replaces Send (asking first, per Settings). With a draft it
  is Queue.
- Switching agent changes the placeholder and hint. So does a thread with no session to continue: a
  reply there starts a new session with the conversation so far.

**Teammate's task.** No composer: "This is @x's task. It runs on their machine, so only they can
reply to it." with Continue on my machine. No restore, start-now or approval buttons. Owners get Stop.

**Approval card** (`ApprovalCard.svelte`). "Claude Code wants to run a command", the command in full,
Approve, Deny, and a countdown. Folds to one line once decided, naming who decided.

**Fork** (`ForkDialog.svelte`) and **Stop** (`StopDialog.svelte`) are sheets. Fork's explanation and
machine list change depending on whose message it is and whether its files were kept. Stop says how
many queued messages it drops, and has "Don't ask again".

**Review** (`diff/`). Takes over the detail column, with Esc to go back and an option to open in its
own window. The page uses a nearly full-width drawer, which on a Mac would just cover the thread.
- File list on the left, with status, stat and viewed tick. Scope menu: all changes or per message.
- Unified or split, hide whitespace, open collapsed. Word-level marks, line numbers, hunk headers with
  skipped-line counts, per-file collapse.
- Omitted files give their reason. "Caught up with main" is noted.
- A markdown file shows as the document (Preview) or its lines (Code), remembered between files. The
  document marks added and changed sections and shows removed text where it was
  (`diff/preview.ts`, `MarkdownPreview`). An edited file's `text` in the `diff` event is its whole new
  text; an added file's patch already is.
- An HTML file (`.html`, `.htm`) shows rendered in the same sandboxed web view (`Preview` / `Code`,
  remembered between files, with `Open` for full size at Desktop, Tablet or Phone width), and its row
  in the turn's changes card has a quick `Preview` button. Fenced ` ```html ` blocks in messages also
  get `Preview` / `Code` and `Open`, opening in `Preview` automatically for full HTML documents.
- Keys: `j`/`k` file, `v` viewed, `w` whitespace. "3 of 7 viewed" in the footer.

**Machines** (`routes/machines`, `MachineCard.svelte`, `FleetMap.svelte`). Summary line, Choose repos,
Add machine. Pending machines. Fleet map. Cards, yours first, then online, then by name. Worker tokens.
- Card: name, OS, uptime, online state. CPU number and sparkline of the last 40 readings. Memory and
  disk gauges. Task slots with moving stripes when busy, and what's running. Agent chips with sign-in
  state and tooltips, usage limit chips, repo count. Footer: build, Update to latest, "Updating when
  idle" or Remove.
- Map: `Canvas` in a `TimelineView`, the same orbits and node sizes. Green dot for a heartbeat, violet
  for a task. Motion only means something happened. Stops when not visible.
- Update only when the machine is yours, or it has no owner and you own the org.

**Overview** (`routes/runs/+page.svelte`). Four stats, filter pills, a native `Table` of tasks with
sortable columns (the page's list isn't sortable).

**Settings** (`routes/settings`). A standard Settings scene (⌘,) with tabs: New tasks, Sending (with
the try-it box), Reviewing, Snooze presets, Confirmations, Appearance, Account. Adds notification
choices and "keep running in the menu bar".

**Others.** Repo picker sheet with search
and space to tick. Add machine with terminal and agent tabs; the connect command masks its token and
the copy doesn't. New org, rename org.

**Rules that must carry over**

| Rule | Source |
|---|---|
| Machines only run their owner's tasks, so the composer offers only yours | `+page.svelte` |
| Only Claude Code has "Ask me"; other agents fall back to edit | `permsFor` |
| Codex permissions have different hints | `permHint` |
| A task counts as seen only while you can see it: key window and app active | `+layout.svelte`, `inbox.visible` |
| Opening a task marks it read; first launch marks everything read | `seen.svelte.ts` |
| Switching org clears everything and reloads | `switchOrg` |
| Notifications carry title and reason only, never agent output | README |

## 8. Design

The product's own tokens say it best: "Status colours carry meaning only." The look is warm grey,
near-black ink and very little else. Nothing is coloured to decorate.

**Native conventions over web ones:** system font (SF Pro and SF Mono, not Inter), a real vibrant
sidebar, unified toolbar, native menus, sheets, popovers and tooltips, standard focus rings, native
context menus instead of hover ⋯ buttons. Toasts stay, because macOS has no equivalent for Undo: a
small bottom-right overlay.

**Colour tokens**, in an asset-free `Color` set with light and dark values from `layout.css`:

| Token | Light | Dark | Meaning |
|---|---|---|---|
| `background` | `#f7f7f5` | `#161615` | Ground |
| `card` | `#ffffff` | `#1d1d1b` | Surfaces |
| `ink` | `#191919` | `#ececE8` | Text, primary buttons, the app's tint |
| `muted` | `#6b6a65` | `#a09f99` | Secondary text |
| `faint` | `#8f8e88` | `#7c7b75` | Tertiary text |
| `border` | `#e6e6e2` | `#2c2c29` | Hairlines |
| `code` | `#f3f3f0` | `#1a1a18` | Code ground |
| `run`, soft, ink | `#8b5cf6` `#f1eafb` `#5b3aa8` | `#a78bfa` `#2a2238` `#c9b5fb` | Running |
| `queue`, soft, ink | `#f08a2e` `#fdf1e6` `#94470a` | `#f5a25a` `#33261a` `#f7c08a` | Queued, waiting, limits |
| `ok`, soft, ink | `#13a05a` `#e6f6ee` `#0b6b3a` | `#3ccf86` `#17291f` `#7fe0ae` | Done, online |
| `err`, soft, ink | `#e5484d` `#fdecec` `#a32323` | `#f2555a` `#331b1c` `#f8a0a3` | Failed, stopped |
| `off` | `#b4b2a9` | `#5b5a55` | Offline |
| `diffAdd`, `diffDel` | `#2da44e` `#e5484d` | `#3fb950` `#f85149` | Tints blended into `card` at the page's percentages |
| `merged` | `#7c3aed` | `#b794f6` | Merged PR |

The sidebar and the window's toolbar are painted `background`, as on the web, rather than left to
the system's materials. The sidebar material takes on the wallpaper's colour, and next to the warm
page it read as a second, cooler grey. Selected rows are neutral rather than the system's blue.

**Type** (points; `.monospacedDigit()` wherever numbers change)

| Use | Size |
|---|---|
| Page heading ("What should we run?") | 28 medium, tight tracking |
| Screen title, thread title | 22 semibold, 19 medium |
| Thread prose | 14.5, line height about 1.7 |
| Composer | 15 for a new task, 14 for a reply |
| Row title, controls | 13 |
| Row detail, meta | 11.5 to 12 |
| Section heading | 11 medium, `faint` |
| Code and diffs | 12 SF Mono, 20 pt lines |

**Shape.** Cards 14, composer 18, pills fully round, one-pixel hairlines. Soft shadows only on the
composer and popovers. Column widths 672 (composer, thread) and 1008 (Machines, Overview).

**Motion**, kept rare, and all of it off with Reduce Motion:
- The running dot breathes, 1.8 s: the page calls it "the one ambient motion in the app, and it means live".
- The shimmer on the activity line, and moving stripes on busy slots.
- Quick and small: rows entering, tool groups opening, a chevron turning. 150 to 250 ms, no bounce.
- The logo's pulse only on sign-in and while connecting, not forever in the sidebar as on the page.

**Marks.** The logo's strands come from `Logo.svelte` as `Path`s. The app icon starts from
`site/brand/app-icon.svg` but needs regenerating: that one is full-bleed, whereas a Mac icon sits on
Apple's grid with margins and a shadow (about 824 in 1024). The menu bar uses a template image from
`mark-small.svg`. Agent icons come from `AgentIcon.svelte`. Other icons are SF Symbols.

**Accessibility.** VoiceOver labels on every dot and icon-only button, carrying what the page's
`aria-label`s say. Status never by colour alone. Dynamic contrast in both themes. Full keyboard use.

## 9. What only the native app does

**Menu bar.** The mark, with a count when something waits. The menu: Waiting on you, Running with
live durations, New Task, Open. Closing the window keeps the app alive, which is what keeps
notifications working; this can be turned off in Settings.

**Notifications.** Fire when an inbox item newly appears, and when `pending_approvals` rises. Clicking
opens the task. Suppressed if you're already looking at it. Never on first load, so launching doesn't
produce a burst. Permission is asked when you first turn them on, not at launch.

**Dock.** Badge shows the inbox count.

**Windows.** A thread or review in its own window, restored on relaunch.

**Links.** `sidefleet://runs/<id>`, used by notifications.

**Keyboard**

| Keys | Action |
|---|---|
| ⌘N | New task |
| ⌘F | Search tasks |
| ⌘⇧I | Open what needs you: the first in Needs you, apart from the task you're on |
| ⌘1 to ⌘3 | Overview, Machines, New task |
| ⌘⌃S, also ⌘B as on the page | Toggle sidebar |
| ⌥⌘↑, ⌥⌘↓ | Previous or next task in the sidebar |
| ⌘⏎ | Send (always); ⏎ follows the send-key setting |
| ⌘. | Stop |
| ⌘⇧D | Review changes |
| ⌘⇧C | Copy branch name |
| ⌘, | Settings |
| Esc | Leave review, clear search |
| `j` `k` `v` `w` | In review, as on the page |

Enter never sends during IME composition. All of these appear in the menu bar, so they can be found.

**Drag and paste.** Images dropped anywhere on a composer's screen, or pasted. Click an inline image
to preview it with Quick Look.

**Security details that differ from a browser**
- Agent output is untrusted. Links open in the browser only for `http`, `https` and `mailto`.
- Remote images in agent markdown don't load by themselves, since that would let a repo's content
  ping an outside server. They show as links. Images stored on the control plane do load.
- `NSAllowsArbitraryLoads` is needed for plain-HTTP self-hosting, with the warning at sign-in.
- Logs never include tokens, cookies or task content.

## 10. How it gets verified

**What I can and can't verify from here.** This box is Linux. I can compile and run `SidefleetKit`,
but I can't compile SwiftUI or see it. So the split below is a real limit, not a formality.

| Layer | Where | How |
|---|---|---|
| Reducer, parser, diff, formats, decoding | Linux, Docker `swift` image (image is available; build not yet tried) | Unit tests, including word-diff cases cross-checked against `parse.ts` |
| Real API and streams | Linux | Integration tests against a real `sidefleet serve` with a throwaway Postgres: create a run, stream with reconnect, inbox, approvals. A fake worker posts events. |
| SwiftUI code compiles | macOS CI or your Mac | `swift build`. A stub SwiftUI module on Linux would catch only my own typos, so it's a stopgap at most. |
| How it looks | macOS CI or your Mac | Demo mode (`--demo`): fixtures and made-up machines and tasks, no network. A script walks the screens in light and dark, screenshots go to CI artifacts, and I read them and iterate. |
| Real behaviour | Your Mac | Against your control plane: notifications, Keychain, menu bar, sleep and wake, GitHub sign-in. These can't be checked in CI. |

The screenshot step on GitHub's runners is itself unproven. If screen capture doesn't work there, the
fallback is rendering windows in-process, which doesn't show materials accurately.

**Not done until:**
- A task can be started, followed live, replied to, stopped, approved, reviewed, restored and forked
  in the app against a real control plane.
- A 5,000-line diff and a 1,000-item thread scroll smoothly. If `LazyVStack` can't, those views move to
  `NSTableView`.
- Dropping the network or sleeping the Mac mid-run recovers without missing or repeating an event.
- Every screen has been looked at in light and dark, and with the window at its minimum size.
- The app is usable with the keyboard alone, and with VoiceOver on the main flows.

## 11. Packaging and CI

- `macos/scripts/bundle.sh` builds release, assembles the `.app` with `Info.plist`, icon and URL
  scheme, and signs ad hoc, or with Developer ID when one is given. Notifications need a real bundle,
  so `swift run` isn't enough for testing them.
- `.github/workflows/macos.yml`, filtered to `macos/**`: build, test, bundle, demo-mode screenshots,
  upload artifacts. Separate from `ci.yml`, so web and Rust changes don't spend macOS minutes.
- Release: later, a `.dmg` or zip attached to GitHub releases. Requires question 4. Updates: a notice
  from the releases page first; Sparkle only if you want it, since it would be a second dependency.
- The repo's rule that `web/` PRs show before and after shots doesn't strictly apply, but the PR will
  show demo-mode screenshots anyway, with made-up data and labelled as such.

## 12. Plan

Each phase ends with something you can run.

| Phase | Delivers | Done when |
|---|---|---|
| 0. Foundation | Package, `SidefleetKit`, API client, SSE, models, reducer, tests, macOS workflow | Tests pass on Linux against a real server; empty app builds on macOS |
| 1. Watch | Sign-in, sidebar, thread replay and live, markdown, tool groups, demo mode | You can follow a real task in the app |
| 2. Act | New task, replies, attachments, stop, approvals, inbox, notifications, Dock badge, fork, restore, PR, snooze, archive | You can run your day from it |
| 3. Review and fleet | Diff review, Machines and map, Overview, Settings, repo picker, add machine, org switch | The page is no longer needed on a Mac, apart from Rooms, Team and Chat apps |
| 4. Finish | Menu bar, windows, keyboard, icon, motion, accessibility, performance, a look at every screen | Section 10's list is met; a bundle you can install |
| 5. Parity | Rooms, Team, Chat apps, invites, worktree cleanup, and the smaller gaps a file-by-file comparison with the page found | Done 2026-11-10 |

## 13. Risks

| Risk | Mitigation |
|---|---|
| UI code written without a Mac in the loop has bugs that only show on a Mac | Question 1. This is the largest risk, and it's why demo-mode screenshots come in phase 1, not at the end. |
| SwiftUI scroll performance on long threads and diffs | Measured limits in section 10, with `NSTableView` as a planned fallback |
| GitHub rejects or degrades sign-in in a `WKWebView` | Developer key still works; option 3B is the way out |
| Embedded sign-in doesn't suit passkeys | Same |
| Ad-hoc signing: Keychain prompts on each rebuild | Only affects development. Developer ID solves it. |
| Parity drift between the web app and the Mac app | Named here as an ongoing cost. Keep `format.ts`'s tables and the Swift ones together in review. |
| No notifications when the app is quit | Menu bar presence by default, and stated plainly in Settings |
