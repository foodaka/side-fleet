# Briefs backlog

Status: spec for phase 2 of [`sidefleet init`](sidefleet-init.md). Builds on the `briefs/` folder
that `init` creates. Review by a second model is a separate feature
([cross-model review](https://github.com/foodaka/side-fleet/pull/151)) and is not part of this one.

## Why

`sidefleet init` gives a repo a `briefs/` folder: one markdown file per task, written so an agent
can do it without asking. Today the person still starts each one by hand. With a backlog, they
write briefs whenever they think of them, run one command, and their idle machines work through
them. The page shows what's queued, running, ready and done.

## User stories

1. I run `sidefleet brief add "Fix the login redirect"` and get
   `briefs/2026-12-07-fix-the-login-redirect.md` from my template, ready to fill in.
2. I run `sidefleet brief queue` and every filled-in brief that isn't done and isn't already
   queued becomes a task on my fleet, each in its own worktree. Idle machines pick them up through
   the existing least-busy routing.
3. Running `sidefleet brief queue` twice doesn't queue anything twice.
4. `sidefleet brief list` shows each brief and where it stands.
5. On the page, a Briefs view per project shows the backlog: queued, running, ready, failed and
   done, with links to each task.
6. When an agent finishes a brief, its change moves the brief into `briefs/done/`, so merging the
   pull request is what marks it done.

## Brief files

A brief is any `briefs/*.md` except `README.md` and `TEMPLATE.md`, and nothing under
`briefs/done/`. Its title is the first `# ` heading with a leading `Brief:` removed, else the file
name without the date prefix and extension.

Optional front matter, only when the file starts with a `---` line, ended by the next `---` line,
`key: value` per line, unknown keys ignored:

```markdown
---
agent: codex
model: gpt-5.5-codex
effort: high
---
# Brief: Fix the login redirect
```

A brief is **filled in** when its `## Goal` section has at least one line of text that isn't an
HTML comment or a template hint (a line starting with `<` and ending with `>`). Briefs that aren't
filled in are listed as "not filled in" and never queued.

## CLI

All in a new `crates/cli/src/brief.rs`, wired into `Cmd::Brief` with subcommands in
`crates/cli/src/main.rs`. `PATH` defaults to the current directory, and the repo root is found the
same way `init` finds it (walk up to the git checkout root; without one, `PATH` itself).

### `sidefleet brief add "<title>" [--path PATH] [--date YYYY-MM-DD] [--json]`

- File name: `briefs/<date>-<slug>.md`, `<date>` today in local time unless `--date`, `<slug>`
  from `crate::init::project_slug(title)` (`brief` when empty), cut to 60 characters at a dash.
- Contents: the repo's `briefs/TEMPLATE.md` when it exists, with `<short name>` in its first
  heading replaced by the title; else the built-in template (the same text `init` writes, from
  `crates/cli/templates/init/briefs/TEMPLATE.md`).
- Never overwrites: when the file exists in `briefs/` or `briefs/done/`, try `-2`, `-3`, ... up to `-99`.
- Creates `briefs/` when missing and says "No briefs/ folder yet, so I made one. Run `sidefleet
  init` for the rest of the setup."
- Prints the path (or `{path}` with `--json`). Exit 0, or 1 on an error.

### `sidefleet brief list [PATH] [--json]`

Lists every brief with its title and state, then a count of `briefs/done/`. State comes from the
control plane when the connection is set up (see Connection), else it's `local`:

| State | Meaning |
|---|---|
| `not filled in` | the Goal section is empty |
| `new` | filled in, never queued |
| `queued`, `running` | its latest task is waiting or running |
| `ready` | its latest task succeeded; review and merge it |
| `failed`, `stopped` | its latest task ended that way; `queue` will send it again |

`--json` prints `{root, repo, briefs: [{path, title, state, run_id, url}], done: <count>}`.

### `sidefleet brief queue [FILES...] [--path PATH] [flags]`

Queues the given briefs, or every brief when none are given.

| Flag | Default | |
|---|---|---|
| `--agent <name>` | front matter, else `claude` | claude, codex, opencode or antigravity; when it differs from front matter's agent, front matter's model and effort are ignored |
| `--model <id>` | front matter, else `sonnet` for claude or empty (the agent's default) for others | |
| `--effort <level>` | front matter, else none | |
| `--worker <id>` | any machine | Pin every brief to one machine. |
| `--permission-mode <mode>` | the machine's default | |
| `--again` | off | Also queue briefs whose latest task succeeded. |
| `--dry-run` | off | Print what would be queued and send nothing. |
| `--json` | off | `{queued: [{path, run_id, url}], skipped: [{path, reason}]}` |

For each brief, in file name order:

1. Skip it when it isn't filled in, fails validation (path, title length, task size, agent, model,
   effort, or permission mode), or when the control plane says its latest task is queued or running,
   or succeeded (unless `--again`). Say why.
2. Else warn if the brief isn't on `origin` yet, and `POST /v1/runs` with `task` (below), `agent`,
   `model`, `effort`, `repo` (the repo identity, the same `sidefleet_worker::detect::identity_for`
   that `init` uses), `isolation: "worktree"`, `failover: true`, `worker_id` when `--worker` is
   given, `permission_mode` when given, and `brief: {path, title, sha256}` (`sha256` of the file's
   bytes, hex).
3. Print `Queued briefs/<file>  <url>` where the url is `<control>/#/runs/<id>` (with any embedded
   URL credentials stripped).

A 409 from the server (another task for the same brief is active, see Server) is reported as
skipped, not as an error. Any other HTTP error stops the command with exit 1 after printing what
was queued so far. No origin remote: exit 1 with init's message about adding one.

The task text, built by a pure, tested function `brief_task(path, contents)`:

```
Work on the brief in `<path>`. Its full text is below.

- Do what Goal says. Done looks like is how you know you're finished. Stay away from what Avoid says.
- Run everything under How to check, and say what you ran and what it printed.
- Read AGENTS.md (or CLAUDE.md) first and follow it.
- As the last step of your change, move the brief to `briefs/done/<file name>` (git mv), so
  merging this work marks the brief done. If the file isn't in your checkout, create
  `briefs/done/<file name>` with the text below. Don't push to the main branch.

---- <path> ----
<contents without front matter>
```

### `sidefleet brief done <FILE> [--path PATH]`

Moves one brief into `briefs/done/` (creating it), with a plain file rename. Never runs git, like
`init`. Refuses to overwrite a file already in `done/`.

### Connection

Same lookup as `init`'s fleet check: control URL from `SIDEFLEET_CONTROL_URL`, else
`SIDEFLEET_CONTROL` in the worker's `worker.env`; the token from `SIDEFLEET_API_TOKEN`. Move the
shared bits out of `init.rs` into a small `crates/cli/src/fleet.rs` (`env_nonempty`, reading
`worker.env`, the control URL, the repo identity) so both use one copy. Never print the token, and
never load a `.env` file from the repo (the same reason as in `init`). `queue` needs both;
without them it exits 1 with: "Set SIDEFLEET_API_TOKEN (an API token from Settings) and run
`sidefleet connect`, or set SIDEFLEET_CONTROL_URL." `list` falls back to local states.

## Server

Migration `crates/server/migrations/0048_briefs.sql` (0047 is taken by cross-model review on
`main`; if the number is taken when this merges, renumber):

```sql
-- The brief file a task came from (root runs only): {path, title, sha256}.
ALTER TABLE runs ADD COLUMN brief jsonb;
CREATE INDEX runs_brief ON runs (org_id, repo, (brief->>'path')) WHERE brief IS NOT NULL;
```

- `CreateRunRequest` gets `brief: Option<BriefRef>` (`{path, title, sha256}`) and `again: bool`.
  Validation: `path` is strictly `briefs/<name>.md` (relative, lowercase `.md`, no subfolders, no
  `..`, no control characters, at most 300 bytes); `title` at most 300 characters; `sha256` 64 hex
  characters or empty. Not allowed with a room task.
- Brief state (shared by the duplicate guard and `GET /v1/briefs`): if any run in the thread is
  active (`running` before `queued`), use that state; otherwise use the latest `kind = 'agent'` run
  (so auxiliary runs such as `pr`, `merge`, `integrate`, `handoff` or `restore` do not mask a
  finished agent run or flip a failed one).
- Duplicate guard: inside `create_run`'s transaction (serialised per org, repo and path with an
  advisory lock), when another root run in the org has the same `repo` and `brief.path` and its
  state is queued or running, return 409 `{error: "this brief is already queued", run_id}`. When
  its latest one succeeded, 409 too unless `again: true`. Archived threads still participate.
- `Run` gets `brief: Option<Value>` (in `RUN_COLUMNS`), so the list and thread carry it. Inbox
  items and push notifications use `brief.title` when present.
- `GET /v1/briefs?repo=<identity>` (repo optional): for each `(repo, brief.path)`, the latest root
  run (omitting archived threads that are no longer active): `[{repo, path, title, sha256, run_id,
  state, agent, model, worker_id, created_at, finished_at, pr}]`, where `state` is computed as
  above (`queued`, `running`, `succeeded`, `failed`, `stopped`) and `pr` is the thread's pull
  request (`{url, state}`) when it has one. Newest first, at most 500.
- `docs/API.md`: a "Briefs" section.

The MCP server and the Mac app are out of scope (they ignore the new field).

## Web

All copy short, plain, sentence case, no em dashes.

1. **Briefs page** at `web/src/routes/briefs/+page.svelte` (`#/briefs`, with `?repo=` to filter):
   one section per project, groups Running, Queued, Ready (succeeded, PR not merged), Failed
   (failed or stopped), Done (PR merged). Each row: title, file path, agent icon, machine, age,
   link to the task, the PR state when there is one. Failed rows get "Queue again", which posts
   the same task again with `again: true` (read the task text from the run). Empty state: "No
   briefs yet. Write one with `sidefleet brief add "<title>"`, then run `sidefleet brief queue`."
2. **Project menu** in `RunList.svelte`: "Briefs" opens the page filtered to that repo.
3. **Sidebar**: a "Briefs" link next to the existing ones, with a count of running plus queued.
4. **Task list and thread page**: a small "Brief" tag with the file name on tasks that came from
   a brief.
5. **Pure helpers** in `web/src/lib/sf/briefs.ts` (no imports, for `node --test`): grouping into
   the five groups, labels, the empty-state command; tests in `briefs.test.ts`.
6. Types in `types.ts` (`BriefRef`, `BriefRow`, `Run.brief`), all optional so the page works
   against a server without this.

## Tests

CLI (`crates/cli/src/brief.rs` unit tests and `crates/cli/tests/` if they exist there):
- file names: date, slug, cut at 60, numbering instead of overwriting.
- template: the repo's `TEMPLATE.md` with the title in it; the built-in one when missing.
- discovery: README, TEMPLATE and `done/` are not briefs; title from the heading or the file name.
- front matter: parsed when present, ignored when not at the top, body without it.
- filled in: empty Goal, Goal with only a hint or comment, Goal with text.
- `brief_task`: has the path, the move-to-done step, the contents, no front matter.
- queue: a fake control plane (a local TCP listener) gets the right body; already queued, running
  and succeeded are skipped; `--again`; a 409 is a skip; `--dry-run` sends nothing; no token gives
  the message and exit 1, without printing any token.
- `done`: moves the file, refuses to overwrite.

Server (`crates/server/tests/api.rs`):
- a run with `brief` stores it and returns it in the list and thread.
- validation errors for bad paths.
- 409 while another task for the brief is queued or running; 409 after success unless `again`.
- `GET /v1/briefs` returns the latest run per brief, filtered by repo, with the PR when present.

Web: `briefs.test.ts`; `pnpm --dir web check` and `build` pass.
