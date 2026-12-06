# Sidefleet

**One control plane for every agent, on machines you own.**

[Website](https://www.sidefleet.xyz) · [Install](#install) · [Quick start](#quick-start) · [API](docs/API.md)

> [!NOTE]
> Sidefleet is under active development: expect rough edges, and things may change between
> versions.

Type a task on a web page, pick an agent, a model and a repo, and a machine you own picks it up:
your desk Mac, a Mac mini, a VPS. It runs Claude Code, Codex, opencode or Antigravity in its own git
worktree and streams the agent's narration back live; reply to keep the conversation going. No API
keys for Claude, Codex or Antigravity: it uses the login already on that machine, so a Google AI Pro
or Ultra plan runs Gemini 4 Neon through Google's own `agy` CLI. opencode brings any other model
(Kimi, GLM, DeepSeek, Qwen through OpenRouter, or local ones). No open ports: machines only make
outbound calls to your control plane. One Rust binary, macOS and Linux.

![A task running on a VPS, streamed live to the page](docs/screenshots/run-live.png)

```
 browser ──HTTP/SSE──▶ sidefleet serve   (control plane: web page + API + Postgres)
                              ▲
                              │ outbound HTTP only (register, heartbeat, claim, events)
                              │
                       sidefleet run ──spawns──▶ claude -p / codex exec --json / opencode run / agy -p
                       (worker on your Mac, VPS, Linux box: cwd = the repo)
```

## Features

- **Bring your agent**: Claude Code, Codex, opencode or Antigravity, chosen per task. Each one runs as its own
  CLI with its own sign-in, and its output is mapped to the same live view. Tasks only go to
  machines that have the chosen agent.
- **Your machines, one page**: every connected machine with its repos, agents, CPU and running
  tasks on a live fleet map. Tasks go to the least busy machine that has the repo and agent, or
  pin one to a machine. Machines can be signed in to different accounts: when one hits its usage
  limit, its task moves to another machine and the page shows "usage limit until 14:00".
- **Isolated by default**: each task gets its own git worktree and branch (`sidefleet/<id>`), so
  several tasks on one repo run side by side without touching your checkout. Choose "In place"
  when a task needs installed dependencies or local config.
- **Survives a machine dropping** (opt-in per task): with "Move if it drops", the worker commits
  and pushes the task's branch to the repo's `origin` at most once a minute while the agent edits.
  If the machine stops responding (a laptop going to sleep), the task moves to another machine with
  the repo and continues from the last pushed commit, with a digest of the thread so far. Off by
  default, because it pushes; only the task's own `sidefleet/...` branch is ever pushed.
- **Start later**: pick "Tonight", "Tomorrow morning" or any date and time in the composer, and
  the task waits until then: no machine picks it up early. The sidebar lists it as scheduled, and
  its page has Start now and Cancel. Chat apps can schedule one too.
- **Restore**: every message's files are snapshotted before and after it, so "Restore to before"
  puts the worktree back to how it was before any message. The conversation carries on, and a
  restore can itself be undone.
- **Fork**: start a new thread from any message, with any agent and model (say, a Claude Code
  thread continued in Codex). The new thread starts on its own branch with the files as they were
  after that message, and its agent gets the conversation up to there as a transcript.
- **Live, and a conversation**: events stream over SSE within milliseconds, survive reloads and
  dropped connections, and replies resume the same agent session like a chat. Reply while it works
  and the message waits its turn, or press Send now to interrupt. Screenshots and other images the
  agent opens show inline, so you can ask for one from your phone. Drop, paste or attach images or files
  (markdown, text, code, PDFs) to a task or reply and the agent gets them too.
- **Waiting on you**: a bell lists every task that needs you, with why and for how long: finished
  and waiting for a reply, failed, paused on a usage limit, or its machine dropped. Each such task
  also gets a marker in the sidebar. A task leaves the list when you open it, reply or dismiss it,
  and what you have seen is kept on the control plane, so it is the same on your phone and laptop.
  Turn on "Notify me" for a push notification when a task starts waiting; it carries only the
  task's title and the reason, never agent output. Snooze a task from its menu ("Tomorrow
  morning", or any date and time; edit the choices in Settings) and it leaves the list and the bell
  until then, or until it finishes, fails or asks you something. Browsers only allow push on HTTPS pages or
  `localhost` (on iPhone, add the page to the Home Screen first). `serve` creates the VAPID key for
  it in `~/.sidefleet/server.env`; elsewhere set `SIDEFLEET_VAPID_PRIVATE_KEY`.
- **Build with your team** (hosted mode): invite people to your org with a link, and everyone sees
  the team's threads, diffs and PRs. Machines are not shared: each runs only its owner's tasks,
  under its owner's agent sign-in. To pick up a teammate's work, "Continue on my machine" forks it
  onto yours. See [Teams and rooms](#teams-and-rooms).
- **Chat with your fleet**: connect the AI assistant you already chat with (Hermes, OpenClaw, Grok Bot,
  Claude Code or any MCP client) on the Chat apps page, and run and check tasks from Telegram,
  WhatsApp or Discord: "fix the failing test in my web repo", "how did it go?", "open a PR". You
  choose what it may do: check on tasks, run them, or also approve commands. With updates in chat
  on, it messages you when a task finishes, fails or needs your OK, and you answer right there.
- **Permission modes**: full access for unattended commands (the default for new tasks on the
  page), read and edit files, read only for questions, or "Ask me": Claude Code edits files on its
  own and asks you on the page (phone included) before anything else, such as a shell command,
  and waits for Approve or Deny.
- **Zero-config workers**: `connect` checks which agents are installed and signed in, finds your
  git checkouts (repos match by their git remote, whatever the folder is called), and installs a
  launchd or systemd service that survives reboots. Or click "Copy prompt" and let Claude Code or
  Codex on the other machine connect itself.
- **Secrets stay put**: anything that looks like a credential is redacted on the worker and again
  on the control plane; tokens are stored as SHA-256 digests and never logged.

![The task box, with running and recent tasks in the sidebar](docs/screenshots/home.png)
![A finished task with its changes, ready for a follow-up](docs/screenshots/run-thread.png)
![Reviewing a task's diff](docs/screenshots/review.png)
![The Machines page](docs/screenshots/machines.png)

## Mac app

A native macOS client that signs in to the same control plane as the page, hosted or your own.
It's early.

**[Download Sidefleet.dmg](https://github.com/foodaka/side-fleet/releases/latest/download/Sidefleet.dmg)**:
macOS 14 or later, Apple silicon and Intel. It's signed and notarized, so it opens without a
warning: open the `.dmg` and drag Sidefleet into Applications. To build it yourself, see
[`macos/`](macos/README.md).

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/foodaka/side-fleet/main/install.sh | sh
```

Downloads a prebuilt `sidefleet` into `~/.local/bin` (no sudo), or builds from source when there
is no release for your platform.

<details>
<summary>Private repo? Install with the GitHub CLI or from a clone</summary>

While the repository is private, the raw URL returns 404. Use the GitHub CLI (`gh auth login`),
which the script then uses for the download:

```bash
gh api repos/foodaka/side-fleet/contents/install.sh -H "Accept: application/vnd.github.raw" | sh
```

Or clone over SSH and build from the checkout, never contacting GitHub:

```bash
git clone git@github.com:foodaka/side-fleet.git && sh side-fleet/install.sh
```

</details>

## Quick start

**1. Start Sidefleet** on the machine that will host the page:

```bash
sidefleet up
```

```
✓ Database ready (its own, on port 55432; data in ~/.sidefleet/pg)
✓ Control plane on http://localhost:7373
✓ This machine connected · Claude Code, Codex
✓ Found 30 git checkouts · 5 with commits this month

Opening your browser, already signed in.
Link didn't open? Run `sidefleet open` for a fresh one.
```

`up` uses `DATABASE_URL` when it is set; otherwise it starts its own Postgres in Docker on a free
port, with its files under `~/.sidefleet/pg` (it never touches a Postgres already on 5432). Without
Docker it says so and stops. It picks another port when 7373 is taken, runs a worker on this
machine when a coding agent is installed, and opens the page with a one-time sign-in link (it works
once, for 60 seconds). It only shows a `connect` line for other machines when the server listens
on an address they can reach. Keys are saved to `~/.sidefleet/server.env`.

**2. Choose how careful agents should be.** The page walks you through signing in, this machine,
and a safety level, then your first task. The safety level is the control plane's enforcement
mode: **Watch only** (the default you're offered: nothing is blocked, Sidefleet notes what Balanced
would have stopped), **Balanced** (destructive actions blocked, production needs your OK) or
**Strict** (every command outside reading and editing files needs your OK). Change it any time
under Control plane, Policies. An install that existed before the control plane stays **Off** until
someone turns it on.

`sidefleet open` opens the page signed in again (a fresh link); `sidefleet key` prints the
developer key for scripts and the API. To run it the manual way, `sidefleet serve` with your own
Postgres still works, and prints the key to paste into the page.

**3. Connect more machines.** On any machine with an agent set up (see [Agents](#agents)), run the
install line, then the connect line the page shows you. The page switches to the compose box as soon as the first
heartbeat lands.

Across networks, put the control plane on [Tailscale](https://tailscale.com) and use its tailnet
IP: no port forwarding, no public exposure. Running it on a VPS or a spare machine is covered in
[HOSTING.md](HOSTING.md).

**No token at hand?** `sidefleet connect --control <url>` without `--token` asks the control plane
to let the machine in: it prints a link and a short code, and the machine joins once someone
approves it under Pending machines on the Machines page (the request expires after ten minutes).

**Hosted, multi-tenant mode.** Setting `SIDEFLEET_GITHUB_CLIENT_ID`,
`SIDEFLEET_GITHUB_CLIENT_SECRET` and `SIDEFLEET_PUBLIC_URL` turns on GitHub sign-in, orgs, per-org
worker tokens and plan limits. What it stores and how to deploy or try it locally:
[HOSTED.md](HOSTED.md).

## Teams and rooms

On a hosted control plane, an org is a team workspace:

- **Invites.** On the Team page, owners make an invite link for one person or many, valid for 1 to
  30 days. Whoever opens it signs in with GitHub and joins. Removing someone revokes their machines'
  tokens and stops their queued tasks.
- **Whose work is whose.** Every task records who started it, with their avatar in the sidebar;
  switch between Mine and Team to see your tasks or everyone's. Only a thread's creator can reply,
  restore, approve its commands or open its PR. The bell and push notifications are only for your
  own tasks.
- **Your machines stay yours, in every org.** A machine runs only the tasks of the person who
  connected it, in every org they belong to: connect it once, and joining a team needs nothing
  more. It counts against the plan of the org it connected to.
- **Rooms** are for working toward one goal together. A room has a goal in one repo, the team's
  notes, and tasks that each run on their owner's machine, in their own worktree. When a task is
  done, its owner presses Add to room to merge its branch into the room branch
  (`sidefleet/room-<id>`, never force-pushed), and new tasks then start from it. Every task's agent
  gets a brief with the goal, the notes and what the other tasks are doing, so it doesn't redo or
  undo a teammate's work. A merge conflict shows its files on the task card, with Ask my agent to
  fix. When the work is finished, Compare on GitHub opens the room branch for one PR.

![A room: four people's tasks toward one goal, two merged, one conflicting, with the team's notes](docs/screenshots/room.png)
![A teammate's running task: watch it, or continue it on your own machine](docs/screenshots/run-teammate.png)
![The Team page: invite links and members](docs/screenshots/team.png)

How it's designed, and what comes next, is in [docs/multiplayer/](docs/multiplayer/README.md).

## Agents

| Agent | Set it up on the machine | Models |
|---|---|---|
| Claude Code | `claude`, sign in once | Opus, Sonnet, Haiku |
| Codex | `codex login` (ChatGPT sign-in or API key) | what `codex debug models` lists for the account, or its default |
| opencode | `opencode auth login`, e.g. OpenRouter; or add `OPENROUTER_API_KEY=…` to `~/.sidefleet/worker.env` | any `provider/model` it lists, e.g. `openrouter/moonshotai/kimi-k2` |
| Antigravity | Google's [Antigravity CLI](https://antigravity.google/docs/cli): run `agy` once and sign in with Google (`agy acp --login` over SSH) | what `agy models` lists for the account, e.g. `gemini-4-neon-high` (the effort is part of the id) |

`sidefleet connect` reports which agents it found and whether they are signed in, and the Machines
page shows the same. Local models (Ollama, LM Studio) run through opencode once you add them as an
opencode provider.

The page's permission modes map onto each agent:

| Mode | Claude Code | Codex | opencode | Antigravity |
|---|---|---|---|---|
| Read & edit files | `acceptEdits` | sandbox `workspace-write` (commands run sandboxed, no network) | shell denied | `--mode accept-edits`, commands refused (a run that gets nothing done because of that fails, and says why) |
| Full access | `bypassPermissions` | no sandbox | all permissions granted | `--dangerously-skip-permissions` |
| Read only | `plan` | sandbox `read-only` | `plan` agent, edits, shell and fetches denied | `--mode plan` |
| Ask me | `acceptEdits`, other tools asked on the page | not offered yet | not offered yet | `--mode accept-edits`, other tools asked on the page by a hook |

With "Ask me", a tool call that `acceptEdits` would refuse shows on the page as a card with
Approve and Deny, and the thread is marked "Waiting on you" in the sidebar. The agent waits until
you decide, or denies the call after 15 minutes (`sidefleet run --approval-timeout <secs>`). Claude
Code's `acceptEdits` already lets simple file commands in the workspace (`mkdir`, `rm`, `ls`)
through without asking; everything else, such as running a script, a network call or an MCP tool,
is asked.

Antigravity can't ask anything when it runs headless, so for "Ask me" (and for orgs that enforce
policies) the worker puts a `PreToolUse` hook for the length of the run in the task's
`.agents/hooks.json`, next to any hooks the repo already has, and takes it out when the task ends.
The hook asks the same way Claude Code's does, so every command, fetch and MCP tool, and anything
outside the workspace, shows on the page. Whatever you have denied in
`~/.gemini/antigravity-cli/settings.json` still applies, and the hook refuses edits to its own
file and to that settings file.

Whatever you have already allowed Claude Code on that machine still applies: rules in
`~/.claude/settings.json`, and the checkout's own `.claude/settings.local.json` (where "don't ask
again" answers go), which the worker copies into each task's worktree while git ignores it.

## Command line

```sh
sidefleet up                          # control plane, its own database and a local worker; opens the page signed in
sidefleet up --service                # the same as a background service
sidefleet open                        # open the page signed in (a fresh one-time link)
sidefleet key                         # print the developer key
sidefleet serve                       # control plane on :7373, plus a local worker (needs Postgres)
sidefleet serve --no-worker           # control plane only
sidefleet serve --install-service     # run serve as a background service
sidefleet connect --control <url> --token <t>   # register this machine, install the service
sidefleet connect --control <url>     # no token: wait for approval on the Machines page
sidefleet connect … --name "Mac mini" --parallel 3 --permission-mode bypassPermissions
sidefleet status                      # saved settings, service and process state, log path
sidefleet disconnect                  # remove the service (settings kept)
sidefleet run                         # worker in the foreground with the saved settings
sidefleet detect                      # what this machine can run, as JSON
sidefleet update                      # pull the latest, reinstall, restart services
```

Every flag can also come from the environment (`SIDEFLEET_BIND`, `DATABASE_URL`,
`SIDEFLEET_DEV_KEY`, `SIDEFLEET_WORKER_TOKENS`, …), a `.env` in the current directory, or
`~/.sidefleet/server.env` / `worker.env`. `sidefleet <command> --help` lists them all. Worker logs
are in `~/.sidefleet/logs/`.

The HTTP API and the lifecycle of a run are documented in [docs/API.md](docs/API.md).

## Develop

```bash
docker compose up -d --wait      # Postgres for local runs and tests
cargo test --workspace           # integration tests create and drop sidefleet_test_* databases
cargo run -p sidefleet -- serve
```

The web UI's build output in `crates/server/web-dist/` is committed so Rust-only installs keep
working, but only by CI: after a change to `web/` lands on main, the `web-dist` workflow rebuilds
it and commits the result. Pull requests change `web/` only and leave `web-dist/` alone (CI fails
otherwise); run `pnpm build` in `web/` to try a change locally, then `git checkout
crates/server/web-dist` before committing. Tagging
`vX.Y.Z` builds release binaries for macOS (arm64, x86_64) and Linux (x86_64, arm64).

## Layout

- `crates/core`: shared models, the agents and the mapping of each one's output to events, redaction.
- `crates/server`: Axum control plane, Postgres via sqlx migrations; embeds the web app.
- `crates/worker`: machine detection, control-plane client, process-group executor, worker loop.
- `crates/cli`: the `sidefleet` binary.
- `web/`: the web UI, SvelteKit + shadcn-svelte. See [web/README.md](web/README.md).
- `site/`: the website at [www.sidefleet.xyz](https://www.sidefleet.xyz), one static page. See
  [site/README.md](site/README.md).

## Known limitations

- **This drives your own agent sign-ins, headless** (Claude, ChatGPT, Google, or the API keys
  opencode uses). Usage counts against those accounts' plans or bills. Check the terms that apply to your
  subscriptions for automated or unattended use, and never share or resell access to an account
  through it.
- Self-hosted, there is a single shared developer key and no TLS of its own. Keep that control
  plane on a private network (LAN or Tailscale), or run the hosted mode behind TLS
  ([HOSTED.md](HOSTED.md)).
- The control plane runs as one process: live events fan out in memory, so it does not scale out
  to several instances yet.
- A thread keeps the agent it started with; to switch, fork it. A fork's agent gets a transcript
  of the messages, replies and tool calls (the newest 32 KB), not the original session, so it
  doesn't see tool output or the agent's thinking.
- A fork that starts from a message's files runs on the machine that has them, so the agent you
  pick must be installed there.
- Restoring puts back the files, not the conversation: the agent still remembers what it did.
  Only tasks in their own worktree can be restored. Snapshots are kept as git refs under
  `refs/sidefleet/snapshots/` (remove with
  `git for-each-ref --format='delete %(refname)' refs/sidefleet/ | git update-ref --stdin`).
- Codex's sandbox only writes inside the worktree, and a worktree's git data lives in the main
  checkout, so `git commit` by Codex can fail under "Read & edit files". Commit from the branch
  afterwards, or use Full access.
- opencode's output format was mapped from its source (1.19), not yet from a live run; its cost is
  what opencode reports per step.
- Antigravity's output format was mapped from Google's headless mode docs, not yet from a live run.
  It reports tokens but no cost.
- Only Claude Code can relay its permission prompts to the page ("Ask me"). For Codex, opencode and
  Antigravity, whatever the mode does not allow is denied.
- Worktrees start from the repo's `HEAD` without untracked or ignored files (`node_modules`,
  `.env`) unless the repo's `.sidefleet/worktree.json` brings them along:
  `{"copy": [".env.local"], "setup": "pnpm install --frozen-lockfile"}`. It is read from the
  checkout on each machine, so it can be committed or kept local; `copy` only takes paths git
  ignores, setup runs once per worktree, and an agent can read anything copied, so list secrets
  deliberately.
  Without APFS, btrfs or XFS, every copy is a full copy: prefer `setup` for large folders.
- Worktrees are kept until you press **Clean up** on the Machines page, which lists what would go
  and what would stay before anything is removed. Only those with no uncommitted or untracked
  files whose commits are on the default branch or were merged as their pull request can go (`gh`
  must be signed in to see squash merges). Ignored files go too; the branch and snapshots stay, and
  a follow-up rebuilds the worktree.
- A follow-up runs only on the machine that holds the session, and waits while it is offline.
- Redaction is pattern-based: a safety net, not a guarantee.
- Windows is not supported.

## License

Sidefleet is under two licenses. The worker, the shared core, the `sidefleet` CLI, `install.sh`
and the Mac app are [MIT](LICENSE-MIT) open source. The control plane (the server and API, the web
app and the website) is source-available under [FSL-1.1-ALv2](LICENSE-FSL-1.1-ALv2): you can
self-host it for your own use, but not offer it as a competing commercial service, and each version
becomes Apache 2.0 two years after release. [LICENSE](LICENSE) lists which directory is under which.
