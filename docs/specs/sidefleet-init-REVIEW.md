# `sidefleet init` review

**Not compiled or tested yet.** Cargo was blocked in the review session, so these edits were checked
by reading only. Before opening the pull request, run:

- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo test -p sidefleet --locked`

## Found and fixed

Safety:

1. **A repo's `.env` could send your API token elsewhere.** Every command loads `.env` from the
   current folder, so a cloned repo could set `SIDEFLEET_CONTROL_URL` and receive your
   `SIDEFLEET_API_TOKEN`. `init` no longer loads that `.env` (`main.rs`). It still loads
   `~/.sidefleet/worker.env` and `server.env`.
2. **Appending to `CLAUDE.md` followed symlinks**, so it could edit a rules file shared with other
   repos. A symlinked `CLAUDE.md` is now left alone.
3. **Fleet check errors printed the control plane's address**, including any password in it. They
   now give a plain reason without the address.
4. **A file created between plan and apply** was already safe from overwriting, but made the command
   exit 1. It's now listed under "Left alone".

Bugs:

5. **Second project page (the known gap).** Without `--project`, no page is added when
   `brain/projects/` already has a `.md` file other than `README.md`. A name typed at the prompt
   counts as given.
6. **Running in a subfolder of a repo** said it wasn't a git checkout and suggested
   `git remote add origin`. It now uses the checkout it's in.
7. **The worker check said "includes this repo" when the worker would never find it**: hidden
   folders, build folders, a checkout inside another one, or a folder that isn't a checkout. This
   uses the worker's own list, so `SKIP_DIRS` in `crates/worker/src/detect.rs` is now `pub`.
8. **An `origin` that is a local path** was reported as "No `origin` remote yet".
9. **A `CLAUDE.md` that isn't UTF-8** made the command exit 1. It's now left alone.
10. **"Next" listed steps for files that weren't written**, and its `git add` could stage your own
    edits to a file that was left alone. It now lists only what the run wrote, and has no `git add`
    outside git.
11. `--project ""` gave an empty title. It now uses the folder name.

The `--repos` hint now says it replaces the current folder. I also removed an unused `Default` and
a redundant check. `--json` has two new `fleet.worker.status` values, `no_checkout` and `skipped`.
I added tests for 2 to 7, 9 and 10. Fixes 1, 8 and 11 have none.

## Checked, no change needed

The flags, file tree, template text, wrong-kind paths, exit codes, dry run and `GET /v1/workers`
match the spec. Every create uses `create_new`. The one test that changes environment variables
holds a lock. No em dashes.

## For Mark to decide

- **`sidefleet up` users are told they aren't connected.** The spec checks `worker.env`, which only
  `connect` writes.
- **The `--repos` hint drops the current folder**, because a worker has only one. Following it can
  hide your other repos.
- **`--minimal` and `--no-examples` leave dead references.** `AGENTS.md` mentions `skills/` and
  `briefs/`, and `briefs/README.md` mentions `TEMPLATE.md`, even when they aren't created.
- **The templates include a real `CLAUDE.md` and `AGENTS.md`**, so an agent working in
  `crates/cli/templates/init/` may follow them. Renaming them (say `AGENTS.md.tmpl`) would avoid it.
- **`sidefleet-init-NOTES.md` and this file** probably shouldn't be merged.
