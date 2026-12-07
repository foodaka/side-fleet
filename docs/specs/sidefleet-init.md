# `sidefleet init`

Status: spec. Phase 1 is what the first pull request builds. Phases 2 to 5 are the direction, not part of it.

## Why

People who run coding agents seriously end up building the same setup by hand: a rules file the
agent reads first, a folder of facts about them and their projects, reusable skills, a few evals,
and a backlog of written briefs. Greg Isenberg's guide
(<https://x.com/gregisenberg/status/2128546860163879229>) lays it out, and a lot of people are now
trying to copy it file by file.

`sidefleet init` sets that folder up in one command, inside the user's own repo, as plain files.
Nothing about it needs the hosted service: the files work with Claude Code, Codex, opencode and
Antigravity whether or not Sidefleet runs them. It also checks that the repo is reachable by the
user's Sidefleet machines, so the next step (queueing briefs for those machines) is one command
away. It's the open source way in: someone follows the guide, runs `sidefleet init`, and is one
`sidefleet connect` from having agents work through their briefs on their own hardware.

## User stories

1. As a developer with a repo and no agent setup, I run `sidefleet init` and get a working
   `AGENTS.md`, a `brain/` folder, one example skill, one example eval and a `briefs/` backlog,
   with short instructions in each file telling me what to fill in.
2. As someone who already has a `CLAUDE.md` or `AGENTS.md`, I run `sidefleet init` and nothing I
   wrote is changed. I'm told which files were created and which were left alone.
3. As someone scripting this across many repos, I run `sidefleet init --yes --name "Mark"` and it
   never prompts.
4. As a Sidefleet user, `sidefleet init` tells me whether this machine's worker will pick up this
   repo, under which identity (`github.com/owner/name`), and what to run if it won't.
5. As a cautious user, `sidefleet init --dry-run` shows me exactly what would be written.

## Command

```
sidefleet init [PATH] [flags]
```

`PATH` defaults to the current directory. It should be a git checkout; when it isn't, `init` still
writes the files but warns that Sidefleet machines only run tasks in git checkouts.

| Flag | Default | |
|---|---|---|
| `--yes`, `-y` | off | Never prompt. Use flag values or the defaults below. Also the behaviour when stdin is not a terminal. |
| `--name <text>` | empty | The person's name, written into `brain/me.md`. Prompted for when interactive and not given. |
| `--project <text>` | the folder name | The project's name, used for `brain/projects/<slug>.md` and in `AGENTS.md`. |
| `--agent-file <both\|agents\|claude>` | `both` | `both`: `AGENTS.md` holds the rules and `CLAUDE.md` is one line, `@AGENTS.md`, so Claude Code reads the same rules. `agents`: only `AGENTS.md`. `claude`: the rules go in `CLAUDE.md` and no `AGENTS.md` is written. |
| `--minimal` | off | Only `AGENTS.md` (and `CLAUDE.md` per `--agent-file`) and `brain/`. No skills, evals or briefs. |
| `--no-examples` | off | Create `skills/`, `evals/` and `briefs/` with only their `README.md`, no example inside. |
| `--dry-run` | off | Print the plan (each path and `create`, `skip (exists)` or `append`) and write nothing. |
| `--no-fleet-check` | off | Skip the "Sidefleet machines" section of the output. |
| `--json` | off | Print the result as JSON (`{root, created: [], skipped: [], appended: [], fleet: {...}}`) for scripts. |

Exit codes: `0` on success (including when every file already existed), `1` on an error such as
`PATH` not existing or not being writable. Nothing is ever partly written on a dry run.

Interactive prompts, only when stdin is a terminal and `--yes` isn't given, each with its default
in brackets and Enter accepting it:

1. `Your name [ ]:`
2. `Project name [<folder>]:`
3. `Agent rules file: both AGENTS.md and CLAUDE.md, AGENTS.md only, or CLAUDE.md only [both]:`

## What it writes

```
AGENTS.md
CLAUDE.md                    (only "@AGENTS.md", with --agent-file both)
brain/
  README.md
  me.md
  voice.md
  facts.md
  decisions.md
  taste.md
  inbox.md
  people/README.md
  projects/<project-slug>.md
skills/
  README.md
  example-skill/SKILL.md
evals/
  README.md
  example-eval/
    grader.md
    cases/001-example.md
    results/.gitkeep
briefs/
  README.md
  TEMPLATE.md
  done/.gitkeep
```

`<project-slug>` is the project name lowercased, with anything other than `a-z`, `0-9` and `-`
turned into `-`, repeated dashes squeezed and dashes trimmed from the ends (`My App!` gives
`my-app`). An empty result falls back to `project`.

Every template lives in the binary (`include_str!` from `crates/cli/templates/`), so `init` works
offline and the templates can be reviewed as plain markdown files. `{{name}}`, `{{project}}`,
`{{project_slug}}` and `{{date}}` (today, `YYYY-MM-DD`, local time) are the only placeholders, and
they're replaced with plain string substitution. No template engine.

### Template contents

The text below is what each file starts with. Wording can be polished in review, but keep each
file short: these are prompts for the person to fill in, not documentation.

**`AGENTS.md`**

```markdown
# {{project}}: how to work here

Read this first, every session.

## Before you start
1. Read `brain/me.md`, `brain/voice.md` and `brain/facts.md`.
2. Read the page for this project in `brain/projects/`.
3. If the task matches a skill in `skills/`, read its `SKILL.md` and follow it.

## Rules
- Never delete anything in `brain/`. If a fact is out of date, mark it `(outdated YYYY-MM-DD)` and add the new one below it.
- Date every new fact you add: `- (YYYY-MM-DD) ...`.
- Ask before anything you can't undo: sending a message or email, posting, paying, deleting data,
  pushing to main, force pushing, or touching production.
- Write things the person will read in `brain/voice.md`'s voice.
- When you get corrected, add the lesson to `brain/inbox.md` so it can become a rule or a skill.
- Record decisions and why in `brain/decisions.md`.

## Working on briefs
Briefs live in `briefs/`. Each one says the goal, what done looks like, what to avoid and how to
check. When you finish one, move it to `briefs/done/` and add a short note at the end saying what
you did and how you checked it.

## Checks
<!-- List the commands that prove a change works, e.g. `cargo test`, `npm test`. -->
```

**`CLAUDE.md`** (with `--agent-file both`): exactly `@AGENTS.md` and a newline.

**`brain/README.md`**: one paragraph: this folder is the long-term memory every agent reads; keep
files short, date facts, never delete, move stale things to an "Outdated" section.

**`brain/me.md`**

```markdown
# Me

Name: {{name}}

## What I'm working on
-

## How I like to work
-

## Things I never want
-
```

**`brain/voice.md`**: headings `## How I write`, `## Words and phrases I use`,
`## Words and phrases I never use`, `## Examples` (paste two or three things you wrote that sound
like you).

**`brain/facts.md`**: `# Facts`, a line "One fact per line, dated. Newest at the bottom.", and
`- ({{date}}) Set up with sidefleet init.`

**`brain/decisions.md`**: `# Decisions`, the line "Date, decision, why, and what we'd need to see to change it.", and an empty example entry.

**`brain/taste.md`**: `# Taste`, with `## Good` and `## Not good` sections and the line "Concrete examples beat adjectives. Link or paste the thing."

**`brain/inbox.md`**: `# Inbox`, with "Anything that annoyed you, any correction you made twice,
any idea. Turn the most expensive one into a rule, a skill or a brief each week."

**`brain/people/README.md`**: one file per person (`people/first-last.md`): who they are, how
they like to communicate, open threads.

**`brain/projects/{{project_slug}}.md`**: `# {{project}}` with `## What it is`, `## Who it's for`,
`## Current focus`, `## Links`.

**`skills/README.md`**: a skill is a folder with a `SKILL.md`: when to use it, the steps, and a
"Mistakes to avoid" list that grows every time the skill goes wrong.

**`skills/example-skill/SKILL.md`**

```markdown
---
name: example-skill
description: One line saying when to use this skill.
---

# Example skill

## When to use
-

## Steps
1.

## Mistakes to avoid
-
```

**`evals/README.md`**: an eval is a folder of cases and a grader; run the agent on each case,
grade it against `grader.md`, and save the result in `results/YYYY-MM-DD.md`. Start with one eval
for the work you redo most often.

**`evals/example-eval/grader.md`**: a list of pass/fail checks, one per line, each objective
enough that two people would agree (for example "No em dashes", "Ends with a question").

**`evals/example-eval/cases/001-example.md`**: `## Input` and `## Notes` sections.

**`briefs/README.md`**: a brief is one task, written so an agent can do it without asking. Put new
ones here as `YYYY-MM-DD-short-name.md` from `TEMPLATE.md`. Finished ones move to `done/`.
Mention that Sidefleet machines will pick these up in a later version.

**`briefs/TEMPLATE.md`**

```markdown
# Brief: <short name>

## Goal

## Done looks like

## Avoid

## How to check
```

## Existing files

`init` never overwrites, truncates or deletes a file. For each path:

- **Doesn't exist:** create it (and its parent folders).
- **Exists:** skip it and list it under "Left alone". This includes an existing `AGENTS.md` or
  `CLAUDE.md`, whatever is in it.
- **One exception, `CLAUDE.md` with `--agent-file both`:** when `CLAUDE.md` exists and doesn't
  already reference `AGENTS.md` (no line that is `@AGENTS.md` after trimming, and no
  `AGENTS.md` mention at all), append two lines: an empty line and `@AGENTS.md`. Report it under
  "Added to". When `AGENTS.md` itself already existed, don't append anything.
- A path that exists as the wrong kind (a file where a folder is needed, or the reverse) is an
  error for that path only: report it, skip it and everything under it, finish the rest, exit `1`.

Running `init` twice in a row therefore creates nothing the second time and says so ("Everything
was already there."). That's the idempotency test.

Files are written with normal permissions (not the private `0600` used for settings).

## Output

```
Set up an agent workspace in /home/mark/code/my-app

Created (17)
  AGENTS.md
  CLAUDE.md
  brain/me.md
  ...
Left alone (1)
  README.md      already there        (only paths init would have written are listed)

Sidefleet machines
  This repo: github.com/mark/my-app
  This machine's worker looks in ~/code (3 levels), which includes this repo.
  It will offer this repo on the Machines page after its next scan.

Next
  1. Fill in brain/me.md and brain/voice.md (5 minutes).
  2. Write your first brief from briefs/TEMPLATE.md.
  3. Commit the new files: git add AGENTS.md CLAUDE.md brain skills evals briefs
```

`init` never runs `git add` or `git commit` itself.

## Connection to Sidefleet

Phase 1 is local and read-only. It makes no network calls unless the user opts in, so the open
source CLI stays useful without an account.

1. **Repo identity.** Read `remote.origin.url` with `git -C <path> config --get remote.origin.url`
   and turn it into an identity with `sidefleet_worker::detect::identity_for`, the same function
   workers use, so what `init` prints matches what the Machines page shows. No remote: say
   "No `origin` remote yet, so Sidefleet machines can't match this repo across machines. Add one
   with `git remote add origin <url>`."
2. **This machine's worker.** Read `worker_env_path()` (`~/.sidefleet/worker.env`, or under
   `SIDEFLEET_CONFIG_DIR`) the same way `status()` does, without printing any value whose key
   looks secret.
   - Not there: "This machine isn't connected to Sidefleet. Run `sidefleet up` to try it on this
     machine, or `sidefleet connect --control <url>` to join your fleet."
   - There: take `SIDEFLEET_REPOS` (default `~`, expanded with `expand_home`) and check whether
     the repo's path is inside it and no more than 3 folders below it (the worker's default
     `--scan-depth`). Say whether this machine's worker will see the repo, and if not, which
     `--repos` value would include it.
3. **Optional fleet check.** When `SIDEFLEET_API_TOKEN` is set (an `sfa_` token, any scope) and
   `SIDEFLEET_CONTROL_URL` or the saved `SIDEFLEET_CONTROL` gives the control plane address, call
   `GET /v1/workers` with `Authorization: Bearer <token>` (5 second timeout) and list the online
   machines whose `capabilities.repos[].id` equals this repo's identity, with the agents each has.
   Any error (network, `401`, `403`, bad JSON) becomes one line, "Couldn't check your fleet: <reason>",
   and never fails the command. The token is never printed or logged.
4. `--no-fleet-check` skips all three.

Code layout, to fit the existing CLI:

- `Cmd::Init { path, yes, name, project, agent_file, minimal, no_examples, dry_run, no_fleet_check, json }`
  in `crates/cli/src/main.rs`, with doc comments in the same plain style as the other commands,
  and a line in the module doc comment at the top of the file.
- The work lives in a new `crates/cli/src/init.rs` (like `up.rs`): a pure
  `plan(opts, root) -> Vec<Action>` that decides create, skip or append for each path, an
  `apply(plan)` that writes, and a separate `fleet_report(root)` for the Sidefleet section. Keeping
  `plan` free of I/O beyond `exists()` checks makes it easy to test.
- Templates in `crates/cli/templates/init/`, mirroring the generated tree.
- `--agent-file` as a `clap::ValueEnum`.
- No new dependencies unless needed; `tempfile` is already a workspace dev dependency for tests.
- README: add `sidefleet init` to the command list next to `up` and `connect`, with one sentence.

## Tests

Unit and integration tests in `crates/cli`, none needing Postgres or the network:

1. On an empty temp folder, `init --yes` creates exactly the tree above, and `CLAUDE.md` is `@AGENTS.md\n`.
2. Running it a second time creates nothing, changes no file (compare contents and mtimes) and reports everything as left alone.
3. An existing `AGENTS.md` with custom text is untouched; the rest is created.
4. An existing `CLAUDE.md` without an `AGENTS.md` reference gets `\n@AGENTS.md\n` appended once; running again doesn't append a second time; one that already has `@AGENTS.md` is untouched.
5. `--agent-file agents` writes no `CLAUDE.md`; `--agent-file claude` writes the rules to `CLAUDE.md` and no `AGENTS.md`.
6. `--minimal` and `--no-examples` produce the documented subsets.
7. `--dry-run` writes nothing and its plan matches what a real run then creates.
8. Placeholders: `--name` and `--project "My App!"` end up in `brain/me.md` and `brain/projects/my-app.md`; no `{{` is left in any generated file.
9. A file where `brain/` should be gives exit `1`, an error for that path, and the other files are still created.
10. Repo inside and outside `SIDEFLEET_REPOS`, and deeper than 3 levels, give the right message (use `SIDEFLEET_CONFIG_DIR` pointing at a temp folder with a hand-written `worker.env`).
11. `--json` output parses and lists the same paths as the text output.

Checks before the pull request, the same ones CI runs:

- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo test --workspace --locked` (the server's integration tests need Postgres via `docker compose up -d`; if it isn't available, run `cargo test -p sidefleet --locked` and say so in the PR)
- `pnpm --dir web check` is not needed: nothing in `web/` changes.

## Out of scope for phase 1

- Any change to the control plane, the database or the Mac app. The web onboarding below is the only web change.
- Queueing briefs as tasks, running evals, a reviewer, or a digest (phases 2 to 5).
- Network calls other than the optional `GET /v1/workers`.
- `git add`, `git commit`, or editing `.gitignore`.
- Upgrading files that an older `init` wrote. A later `init --update` can add new templates only.

## Onboarding on the web

The same files, set up from the page instead of the terminal, and filled in from a short interview
instead of left as blank templates. Built in the web app only; the Mac app follows in its own
pull request. No new server endpoints: everything goes through runs that already exist
(`POST /v1/runs`, `POST /v1/runs/:id/messages`, `POST /v1/runs/:id/pr`, `GET /v1/runs/:id`), so the
files are written by an agent on the person's own machine, in its own worktree, and nothing is
ever committed to their main branch.

### New projects (the New project dialog)

1. **The choice.** Under the name field: a switch, "Set up agent files for this repo", with a
   small preview of the tree it adds (`AGENTS.md`, `CLAUDE.md`, `brain/me.md`, `brain/voice.md`,
   `brain/facts.md`, `brain/projects/<name>.md`, `briefs/`). It's on for an empty repo. For a
   clone it's off, with the note "If the repo already has CLAUDE.md or AGENTS.md, they're left
   alone": the page can't see inside a repo before it's cloned, so the agent checks once it is.
   The person can turn it on or off either way.
2. **The interview.** After the repo is made, and only when the switch is on, the dialog asks
   up to 10 questions, one screen, each optional, with a short example as the placeholder:
   1. What is this project, in a sentence or two?
   2. Who is it for?
   3. What does it need to do well right now?
   4. What's your name, and what do you do?
   5. How do you like to work with agents (ask first, or get on with it)?
   6. How do you write? Paste a sentence or two that sounds like you.
   7. Words or phrases you never want in anything written for you?
   8. What must agents never do here? (for example push to main, touch production, send email)
   9. Facts every agent should know (stack, where it runs, accounts, links)?
   10. Anything else an agent would get wrong without being told?
   "Skip" leaves that answer out. Evals and taste are not part of onboarding.
3. **The run.** "Set up agent files" starts a run on the machine that made the repo
   (`POST /v1/runs` with `worker_id`, `isolation: worktree`, `permission_mode: acceptEdits`, the
   agent the composer used last if that machine has it, else the first one it has). Its task holds
   the answers and asks the agent to write `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`),
   `brain/me.md`, `brain/voice.md`, `brain/facts.md` and `brain/projects/<slug>.md` from them,
   using the layout in this spec, in the person's words, with dated facts, never inventing what
   wasn't said, and leaving every existing file alone (an existing `CLAUDE.md` only gets
   `@AGENTS.md` appended when it doesn't mention `AGENTS.md`). It also writes the empty
   `brain/decisions.md`, `brain/inbox.md`, `brain/people/README.md`, `briefs/README.md` and
   `briefs/TEMPLATE.md`.
4. **Delivery.** The page remembers the run (in this browser) and, when it succeeds, asks for a
   pull request with `POST /v1/runs/:id/pr` (`title: "Add agent files"`). A repo without a
   remote can't have a pull request, so its changes stay on the run's own branch and the thread
   shows them, with the existing actions to bring them into the checkout. Either way nothing is
   committed straight to the person's branch.
5. **First brief.** The last screen asks "What's one task you'd hand an agent today?". An answer
   is saved as `briefs/<date>-first-brief.md` by the setup run and also starts its own task in
   the repo right away (`POST /v1/runs`, same machine and agent), and the page opens that task so
   they can watch it. Leaving it empty opens the setup task instead.

### Existing projects (the project menu)

1. **The entry point.** Each project's menu in the sidebar gets "Add agent files…", enabled
   when one of your online machines has the repo. There is no switch in New project for these.
2. **Reading the repo.** The dialog starts a read-only run (`permission_mode: plan`, its own
   worktree) that reads the README, any `CLAUDE.md` or `AGENTS.md`, `docs/`, the package or build
   files and the last 50 commits, and ends its reply with one fenced `json` block:
   `{"summary": "...", "found": ["..."], "conflicts": ["..."], "questions": ["...", "..."]}`, with
   3 to 5 questions about only what it couldn't find out (who it's for, voice, what agents must
   never do, current focus). The page shows the summary, what it found, any conflicts, and the
   questions. If the block is missing or can't be read, it falls back to four default questions.
3. **The gaps interview.** The person answers the 3 to 5 questions (each optional).
4. **Writing.** "Write agent files" sends a follow-up in the same thread
   (`POST /v1/runs/:id/messages`, `permission_mode: acceptEdits`), so the same agent, worktree and
   context write `brain/facts.md`, `brain/projects/<slug>.md` and `brain/decisions.md` from what it
   read plus the answers. Every line drafted from the repo ends with its source in brackets, for
   example `[README.md]`, `[docs/setup.md]` or `[commit 3f2a1c9]`; lines from answers end with
   `[you, YYYY-MM-DD]`. It also writes `AGENTS.md`, `brain/me.md` and `brain/voice.md` when they
   don't exist. It never changes an existing file, except appending `@AGENTS.md` to a `CLAUDE.md`
   that doesn't mention it. When what it read disagrees with itself or with an answer (two
   different test commands, a rule in `CLAUDE.md` that the README contradicts), it lists that
   under `## Conflicts` in `brain/decisions.md` for the person to settle, and doesn't pick one.
5. **Delivery.** As for new projects: a pull request when the run succeeds, with a description
   that lists every file added or appended to and the conflicts, so the pull request's diff is the
   whole change.

### Where the code goes

- `web/src/lib/sf/agentFiles.ts`: the questions, the tree preview, the task text for each run,
  reading the JSON block out of a reply, and which repos can have a pull request. Plain functions,
  no Svelte, so they can be tested with `node --test`.
- `web/src/lib/sf/agentFiles.svelte.ts`: the runs waiting for a pull request, kept in
  `localStorage`, and the watcher that asks for it once a run succeeds (once per run).
- `web/src/lib/sf/ui/AgentFilesInterview.svelte`: the question list, shared by both flows.
- `web/src/lib/sf/ui/AddAgentFiles.svelte`: the existing-project dialog.
- Changes to `NewProject.svelte` (the switch, preview and the extra steps), `RunList.svelte` (the
  menu item) and the layout (mounting the dialog and the watcher).

### Tests

- `node --test web/src/lib/sf/agentFiles.test.ts`: the task text carries every answer and the
  "never overwrite" rule, skipped answers are left out, the JSON block parses (and a broken one
  falls back), question counts stay within 3 to 5, and the remote check.
- `pnpm --dir web check` and `pnpm --dir web build`.
- By hand against a mock API: the switch default for empty and clone, the interview, the first
  brief, the existing-project dialog with a reply that has the block and one that doesn't.

## Later phases

These turn the folder into the loop: brief, run, review, score, learn. Each needs its own spec.

**Phase 2: briefs backlog.** `sidefleet brief add "<title>"` writes a brief from the template;
`sidefleet brief queue` sends every brief not yet in `done/` to `POST /v1/runs` (repo by identity,
the brief as the task, `isolation: worktree`). Idle machines already pull work, so the existing
least-busy rules spread briefs across the fleet. The control plane records which brief file a run
came from so the page can show the backlog.

**Phase 3: a reviewer on a different model.** When a run finishes, start a second run in the same
thread with another agent (for example Codex reviewing Claude Code), told to check the change
against the brief's "How to check", the repo's checks and `brain/taste.md`. Its verdict goes on the
thread before anything reaches the person's phone. Uses the existing agent switch in
`POST /v1/runs/:id/messages`.

**Phase 4: evals.** `sidefleet eval run <name>` runs each case through an agent on a machine,
grades it against `grader.md` with a second model, and writes `evals/<name>/results/<date>.md`
with the pass rate. The page charts pass rate over time per eval.

**Phase 5: the nightly run and digest.** A scheduled automation (see
`docs/multiplayer/07-automations-and-plans.md`) queues the backlog overnight, runs the reviewer and
the evals, and sends one digest in the morning: what shipped, what failed, what needs a decision.
A second nightly job reads the day's threads and proposes additions to `brain/` and to the
skills' "Mistakes to avoid" lists, as a pull request the person approves.
