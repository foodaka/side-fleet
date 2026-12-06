# `sidefleet init` phase 1 notes

## What was built

- Saved the spec unchanged to `docs/specs/sidefleet-init.md`.
- Added 20 embedded templates under `crates/cli/templates/init/` mirroring the generated workspace tree (`AGENTS.md`, `CLAUDE.md`, `brain/`, `skills/`, `evals/`, `briefs/`, plus `.gitkeep` files for `evals/example-eval/results/` and `briefs/done/`).
- Implemented `crates/cli/src/init.rs`:
  - `AgentFile` (`both`, `agents`, `claude`) as a `clap::ValueEnum`.
  - Pure `plan(opts, root) -> Vec<Action>` and `apply(actions, root) -> Report`, using `OpenOptions::create_new` for creations and `OpenOptions::append` for the `CLAUDE.md` exception so existing files are never overwritten or truncated.
  - Wrong-kind path handling: reports one error for a blocking file ancestor (such as a file at `brain`) or a directory where a file is needed, skips only that subtree, finishes the rest, and returns `Ok(false)` so `main` exits with code `1`.
  - Interactive prompts (when stdin is a terminal and neither `--yes` nor `--json` is set) with defaults in brackets.
  - Plain string substitution for `{{name}}`, `{{project}}`, `{{project_slug}}` and `{{date}}` (local time via `chrono::Local::now()`).
  - `fleet_report(root)` for repo identity (`git -C <path> config --get remote.origin.url` + `sidefleet_worker::detect::identity_for`), local worker coverage against `worker_env_path()` (`SIDEFLEET_REPOS`, 3-level scan depth), and optional `GET /v1/workers` when `SIDEFLEET_API_TOKEN` and a control URL are set (5s timeout, token never printed, errors redacted and turned into a single line).
  - Text, `--dry-run`, and `--json` output formatters.
  - Unit tests in `crates/cli/src/init.rs` covering all 11 test cases from the spec plus extra checks for directory-where-file-is-needed, missing path, and `/v1/workers` response parsing.
- Wired `Cmd::Init` and its module doc line in `crates/cli/src/main.rs`, plus a clap flag-parsing unit test.
- Added `chrono.workspace = true` and `[dev-dependencies] tempfile.workspace = true` to `crates/cli/Cargo.toml` (both already in `[workspace.dependencies]`), and added `"chrono"` and `"tempfile"` to the `sidefleet` package entry in `Cargo.lock`.
- Added a one-line entry for `sidefleet init` above `sidefleet up` in `README.md`.

## Things to verify when building and testing

- Because shell commands were disabled in this session, `cargo clippy` and `cargo test` have not been run yet. Run:
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test -p sidefleet --locked` (or `cargo test --workspace --locked` with Postgres running)
- `Cargo.lock` was updated by hand to add `"chrono"` and `"tempfile"` (both already single-version entries in `Cargo.lock`) to the `sidefleet` package's dependency list so `--locked` passes right away. If Cargo expects any lockfile formatting difference, running `cargo check` once will confirm or refresh it.
- For `--no-examples`, `briefs/` gets only `briefs/README.md` (omitting `briefs/TEMPLATE.md` and `briefs/done/.gitkeep`), matching the spec wording "Create `skills/`, `evals/` and `briefs/` with only their `README.md`, no example inside." If you would rather keep `briefs/TEMPLATE.md` and `briefs/done/.gitkeep` under `--no-examples`, adjust the `if !opts.no_examples` guard in `desired_files` in `crates/cli/src/init.rs`.
- When `--json` is passed on an interactive terminal without `--yes`, prompts are skipped so stdout stays valid JSON.
