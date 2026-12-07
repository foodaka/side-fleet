//! `sidefleet brief`: manage markdown task briefs in `briefs/` and queue them on
//! your Sidefleet machines.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::fleet;

const HTTP_TIMEOUT_SECS: u64 = 15;
const MAX_PATH_BYTES: usize = 300;
const MAX_TITLE_CHARS: usize = 300;

#[derive(Subcommand)]
pub enum BriefCmd {
    /// Create a new brief in briefs/ from the template.
    Add {
        /// Short title for the brief.
        title: String,
        /// Folder inside the repo (default: current directory).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Date prefix YYYY-MM-DD (default: today in local time).
        #[arg(long)]
        date: Option<String>,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// List briefs in briefs/ with their state.
    List {
        /// Folder inside the repo (default: current directory).
        path: Option<PathBuf>,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Queue filled-in briefs as tasks on your Sidefleet machines.
    Queue {
        /// Brief files to queue (default: every brief in briefs/).
        files: Vec<PathBuf>,
        /// Folder inside the repo (default: current directory).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Coding agent: claude, codex, opencode or antigravity (default: front matter, else claude).
        #[arg(long)]
        agent: Option<String>,
        /// Model id (default: front matter, else the agent's default).
        #[arg(long)]
        model: Option<String>,
        /// Reasoning effort (default: front matter, else none).
        #[arg(long)]
        effort: Option<String>,
        /// Pin every brief to one machine.
        #[arg(long)]
        worker: Option<String>,
        /// Permission mode (default: the machine's default).
        #[arg(long)]
        permission_mode: Option<String>,
        /// Also queue briefs whose latest task succeeded.
        #[arg(long)]
        again: bool,
        /// Print what would be queued and send nothing.
        #[arg(long)]
        dry_run: bool,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Move one brief into briefs/done/.
    Done {
        /// Brief file to move (e.g. briefs/2026-12-07-fix-login.md).
        file: PathBuf,
        /// Folder inside the repo (default: current directory).
        #[arg(long)]
        path: Option<PathBuf>,
    },
}

/// Optional YAML-like front matter at the very top of a brief file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub agent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// A brief file discovered on disk under `briefs/`.
#[derive(Debug, Clone)]
pub struct LocalBrief {
    /// Relative path, always `briefs/<file_name>`.
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub filled_in: bool,
    pub front_matter: FrontMatter,
    pub contents: String,
    pub sha256: String,
}

/// Server record returned by `GET /v1/briefs`.
#[derive(Debug, Clone, Deserialize)]
struct ServerBrief {
    path: String,
    run_id: String,
    state: String,
}

/// Output entry for `brief list`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ListBriefEntry {
    pub path: String,
    pub title: String,
    pub state: String,
    pub run_id: Option<String>,
    pub url: Option<String>,
}

/// Result of [`list_briefs`].
#[derive(Debug, Clone)]
pub struct ListOutcome {
    pub root: PathBuf,
    pub repo: Option<String>,
    pub briefs: Vec<ListBriefEntry>,
    pub done: usize,
    pub warning: Option<String>,
}

/// Output entry for a queued (or would-be-queued) brief.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct QueuedEntry {
    pub path: String,
    pub run_id: Option<String>,
    pub url: Option<String>,
}

/// Output entry for a skipped brief.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SkippedEntry {
    pub path: String,
    pub reason: String,
}

/// Options for [`queue_briefs`].
#[derive(Debug, Clone, Default)]
pub struct QueueOpts {
    pub files: Vec<PathBuf>,
    /// Folder relative file arguments resolve against first (default: repo root).
    pub base_dir: Option<PathBuf>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub worker: Option<String>,
    pub permission_mode: Option<String>,
    pub again: bool,
    pub dry_run: bool,
}

/// Result of [`queue_briefs`].
#[derive(Debug, Clone)]
pub struct QueueOutcome {
    pub ok: bool,
    pub queued: Vec<QueuedEntry>,
    pub skipped: Vec<SkippedEntry>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

/// Run a `sidefleet brief` subcommand. Returns `Ok(true)` for exit 0, `Ok(false)`
/// when an error message was already printed and main should exit 1.
pub async fn run(cmd: BriefCmd) -> Result<bool> {
    match cmd {
        BriefCmd::Add { title, path, date, json } => run_add(&title, path, date.as_deref(), json),
        BriefCmd::List { path, json } => run_list(path, json).await,
        BriefCmd::Queue {
            files,
            path,
            agent,
            model,
            effort,
            worker,
            permission_mode,
            again,
            dry_run,
            json,
        } => {
            let opts = QueueOpts {
                files,
                base_dir: None,
                agent,
                model,
                effort,
                worker,
                permission_mode,
                again,
                dry_run,
            };
            run_queue(path, opts, json).await
        }
        BriefCmd::Done { file, path } => run_done(&file, path),
    }
}

// ---- pure helpers ----

/// Parse optional `---` front matter at the very start of `contents`.
/// Returns `(front_matter, body_without_front_matter)`.
pub fn parse_front_matter(contents: &str) -> (FrontMatter, &str) {
    let first_end = contents.find('\n').unwrap_or(contents.len());
    let first_line = contents[..first_end].trim_end_matches('\r');
    if first_line != "---" || first_end == contents.len() {
        return (FrontMatter::default(), contents);
    }

    let mut pos = first_end + 1;
    let mut fm = FrontMatter::default();
    while pos <= contents.len() {
        let rest = &contents[pos..];
        let (line_raw, next_pos) = match rest.find('\n') {
            Some(i) => (&rest[..i], pos + i + 1),
            None => (rest, contents.len()),
        };
        let line = line_raw.trim_end_matches('\r');
        if line == "---" {
            return (fm, &contents[next_pos..]);
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() {
                match key {
                    "agent" => fm.agent = Some(val.to_string()),
                    "model" => fm.model = Some(val.to_string()),
                    "effort" => fm.effort = Some(val.to_string()),
                    _ => {}
                }
            }
        }
        if next_pos == contents.len() {
            break;
        }
        pos = next_pos;
    }

    (FrontMatter::default(), contents)
}

/// First `# ` heading (with a leading `Brief:` removed), else `file_name` without
/// its `YYYY-MM-DD-` prefix and `.md` extension.
pub fn brief_title(contents: &str, file_name: &str) -> String {
    let (_, body) = parse_front_matter(contents);
    for line in body.lines() {
        if let Some(rest) = line.trim_end().strip_prefix("# ") {
            let rest = rest.trim();
            let stripped = rest
                .strip_prefix("Brief:")
                .or_else(|| rest.strip_prefix("brief:"))
                .map(str::trim)
                .unwrap_or(rest);
            if !stripped.is_empty() {
                return stripped.to_string();
            }
        }
    }
    title_from_filename(file_name)
}

fn title_from_filename(file_name: &str) -> String {
    let stem = file_name.strip_suffix(".md").unwrap_or(file_name);
    let b = stem.as_bytes();
    if b.len() > 11
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10] == b'-'
    {
        stem[11..].to_string()
    } else {
        stem.to_string()
    }
}

/// True when `## Goal` has at least one non-empty line that is neither an HTML
/// comment (`<!-- ... -->`) nor a template hint (a line starting with `<` and ending with `>`).
pub fn is_filled_in(contents: &str) -> bool {
    let (_, body) = parse_front_matter(contents);
    let mut in_goal = false;
    let mut in_comment = false;

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if !in_goal {
            if line.eq_ignore_ascii_case("## goal") {
                in_goal = true;
            }
            continue;
        }
        if !in_comment && (line.starts_with("## ") || line.starts_with("# ")) {
            break;
        }
        let stripped = strip_html_comments(line, &mut in_comment);
        let text = stripped.trim();
        if text.is_empty() {
            continue;
        }
        if text.starts_with('<') && text.ends_with('>') {
            continue;
        }
        return true;
    }

    false
}

fn strip_html_comments(mut s: &str, in_comment: &mut bool) -> String {
    let mut out = String::new();
    while !s.is_empty() {
        if *in_comment {
            if let Some(end) = s.find("-->") {
                s = &s[end + 3..];
                *in_comment = false;
            } else {
                return out;
            }
        } else if let Some(start) = s.find("<!--") {
            out.push_str(&s[..start]);
            s = &s[start + 4..];
            *in_comment = true;
        } else {
            out.push_str(s);
            break;
        }
    }
    out
}

/// Slug from `crate::init::project_slug(title)` (`"brief"` when empty), cut to
/// at most 60 characters at a dash.
pub fn brief_slug(title: &str) -> String {
    if !title.chars().any(|c| c.is_ascii_alphanumeric()) {
        return "brief".into();
    }
    let slug = crate::init::project_slug(title);
    if slug.len() <= 60 {
        return slug;
    }
    let cut = &slug[..60];
    if slug.as_bytes()[60] == b'-' {
        return cut.trim_end_matches('-').to_string();
    }
    match cut.rfind('-') {
        Some(idx) if idx > 0 => cut[..idx].to_string(),
        _ => cut.to_string(),
    }
}

/// Replace `<short name>` in the template's first `# ` heading with `title`.
pub fn render_template(template: &str, title: &str) -> String {
    let mut out = String::with_capacity(template.len() + title.len());
    let mut replaced = false;
    for chunk in template.split_inclusive('\n') {
        if !replaced && chunk.starts_with("# ") && chunk.contains("<short name>") {
            out.push_str(&chunk.replacen("<short name>", title, 1));
            replaced = true;
        } else {
            out.push_str(chunk);
        }
    }
    out
}

/// Build the task prompt sent to `POST /v1/runs` for a brief file.
pub fn brief_task(path: &str, contents: &str) -> String {
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    let (_, body) = parse_front_matter(contents);
    let body = body.trim_start_matches(['\r', '\n']);
    format!(
        concat!(
            "Work on the brief in `{path}`. Its full text is below.\n",
            "\n",
            "- Do what Goal says. Done looks like is how you know you're finished. Stay away from what Avoid says.\n",
            "- Run everything under How to check, and say what you ran and what it printed.\n",
            "- Read AGENTS.md (or CLAUDE.md) first and follow it.\n",
            "- As the last step of your change, move the brief to `briefs/done/{file_name}` (git mv), so\n",
            "  merging this work marks the brief done. If the file isn't in your checkout, create\n",
            "  `briefs/done/{file_name}` with the text below. Don't push to the main branch.\n",
            "\n",
            "---- {path} ----\n",
            "{body}"
        ),
        path = path,
        file_name = file_name,
        body = body,
    )
}

/// Lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Match lowercase `.md` brief files only, excluding `README.md` and `TEMPLATE.md`.
fn is_brief_filename(name: &str) -> bool {
    name.ends_with(".md")
        && !name.eq_ignore_ascii_case("README.md")
        && !name.eq_ignore_ascii_case("TEMPLATE.md")
}

/// Resolve `(agent, model, effort)` for a brief. When `--agent` differs from the
/// front matter's agent (default `claude`), ignore the front matter's model and effort
/// so another agent's settings are never sent to the wrong agent.
fn resolve_agent_settings<'a>(
    opts: &'a QueueOpts,
    fm: &'a FrontMatter,
) -> (&'a str, &'a str, Option<&'a str>) {
    let fm_agent = fm.agent.as_deref().unwrap_or("claude");
    let agent = opts.agent.as_deref().unwrap_or(fm_agent);
    let same_agent = opts.agent.is_none() || agent == fm_agent;

    let fm_model = if same_agent { fm.model.as_deref() } else { None };
    let fm_effort = if same_agent { fm.effort.as_deref() } else { None };

    let model = opts
        .model
        .as_deref()
        .or(fm_model)
        .unwrap_or(if agent == "claude" { "sonnet" } else { "" });
    let effort = opts.effort.as_deref().or(fm_effort);
    (agent, model, effort)
}

/// Pre-flight check matching the server's limits so one invalid brief is skipped
/// cleanly instead of aborting the whole queue run with a 400.
fn validate_for_queue(
    brief: &LocalBrief,
    task: &str,
    agent_str: &str,
    model: &str,
    effort: Option<&str>,
    permission_mode: Option<&str>,
) -> Result<(), String> {
    let path = brief.path.trim();
    let path_ok = path.len() <= MAX_PATH_BYTES
        && path
            .strip_prefix("briefs/")
            .and_then(|rest| rest.strip_suffix(".md"))
            .is_some_and(|stem| {
                !stem.is_empty()
                    && !stem.contains('/')
                    && !stem.contains('\\')
                    && !stem.contains("..")
                    && stem != "."
                    && !stem.chars().any(char::is_control)
            });
    if !path_ok {
        return Err(format!(
            "invalid brief path (must be briefs/<name>.md, no .., at most {MAX_PATH_BYTES} bytes)"
        ));
    }

    if brief.title.trim().chars().count() > MAX_TITLE_CHARS {
        return Err(format!("brief title is over {MAX_TITLE_CHARS} characters"));
    }

    if task.len() > sidefleet_server::routes::MAX_TASK_BYTES {
        return Err(format!(
            "brief is too large ({} bytes; limit is {})",
            task.len(),
            sidefleet_server::routes::MAX_TASK_BYTES
        ));
    }

    let Some(parsed_agent) = sidefleet_core::Agent::parse(agent_str) else {
        let all: Vec<&str> = sidefleet_core::AGENTS
            .iter()
            .map(sidefleet_core::Agent::as_str)
            .collect();
        return Err(format!(
            "unknown agent {agent_str:?} (must be one of {})",
            all.join(", ")
        ));
    };

    parsed_agent.check_model(model)?;
    if let Some(e) = effort {
        parsed_agent.check_effort(e)?;
    }

    if let Some(pm) = permission_mode {
        if !sidefleet_core::PERMISSION_MODES.contains(&pm) {
            return Err(format!(
                "permission mode must be one of {}",
                sidefleet_core::PERMISSION_MODES.join(", ")
            ));
        }
        if pm == sidefleet_core::ASK_MODE && parsed_agent != sidefleet_core::Agent::Claude {
            return Err("permission mode 'ask' is only supported for claude".into());
        }
    }

    Ok(())
}

fn load_brief(full_path: &Path, file_name: &str) -> Result<LocalBrief> {
    let bytes = std::fs::read(full_path)
        .with_context(|| format!("reading {}", full_path.display()))?;
    let sha256 = sha256_hex_bytes(&bytes);
    let contents = String::from_utf8_lossy(&bytes).into_owned();
    let (front_matter, _) = parse_front_matter(&contents);
    let title = brief_title(&contents, file_name);
    let filled_in = is_filled_in(&contents);
    Ok(LocalBrief {
        path: format!("briefs/{file_name}"),
        file_name: file_name.to_string(),
        title,
        filled_in,
        front_matter,
        contents,
        sha256,
    })
}

/// Discover all briefs under `root/briefs/` (sorted by file name) and count `.md` files
/// under `root/briefs/done/`.
pub fn discover_briefs(root: &Path) -> Result<(Vec<LocalBrief>, usize)> {
    let briefs_dir = root.join("briefs");
    if !briefs_dir.is_dir() {
        return Ok((Vec::new(), 0));
    }

    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(&briefs_dir)
        .with_context(|| format!("reading {}", briefs_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !is_brief_filename(&name) {
            continue;
        }
        entries.push((name, path));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut briefs = Vec::with_capacity(entries.len());
    for (name, path) in entries {
        briefs.push(load_brief(&path, &name)?);
    }

    let done_dir = briefs_dir.join("done");
    let done = if done_dir.is_dir() {
        std::fs::read_dir(&done_dir)
            .with_context(|| format!("reading {}", done_dir.display()))?
            .filter_map(Result::ok)
            .filter(|e| {
                let p = e.path();
                p.is_file()
                    && e.file_name()
                        .to_str()
                        .is_some_and(|n| n.ends_with(".md") && !n.eq_ignore_ascii_case("README.md"))
            })
            .count()
    } else {
        0
    };

    Ok((briefs, done))
}

fn validate_date(date: &str) -> Result<String> {
    let d = date.trim();
    if d.len() != 10 || chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_err() {
        bail!("--date must be YYYY-MM-DD (got {d:?})");
    }
    Ok(d.to_string())
}

fn today_local() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Create a new brief file in `root/briefs/`. Returns `(relative_path, created_briefs_dir)`.
/// Treats a name as taken if it already exists in `briefs/` or `briefs/done/`.
pub fn add_brief(root: &Path, title: &str, date: &str) -> Result<(String, bool)> {
    let title = title.trim();
    if title.is_empty() {
        bail!("brief title must not be empty");
    }
    let date = validate_date(date)?;
    let briefs_dir = root.join("briefs");
    let created_dir = !briefs_dir.exists();
    if created_dir {
        std::fs::create_dir_all(&briefs_dir)
            .with_context(|| format!("creating {}", briefs_dir.display()))?;
    } else if !briefs_dir.is_dir() {
        bail!("{} exists and is not a directory", briefs_dir.display());
    }

    let template_path = briefs_dir.join("TEMPLATE.md");
    let template = if template_path.is_file() {
        std::fs::read_to_string(&template_path)
            .with_context(|| format!("reading {}", template_path.display()))?
    } else {
        crate::init::TPL_BRIEFS_TEMPLATE.to_string()
    };
    let rendered = render_template(&template, title);
    let slug = brief_slug(title);
    let done_dir = briefs_dir.join("done");

    for n in 1..=99u32 {
        let name = if n == 1 {
            format!("{date}-{slug}.md")
        } else {
            format!("{date}-{slug}-{n}.md")
        };
        let done_path = done_dir.join(&name);
        if done_path.exists() || std::fs::symlink_metadata(&done_path).is_ok() {
            continue;
        }
        let full = briefs_dir.join(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&full)
        {
            Ok(mut f) => {
                f.write_all(rendered.as_bytes())
                    .with_context(|| format!("writing {}", full.display()))?;
                return Ok((format!("briefs/{name}"), created_dir));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("creating {}", full.display())),
        }
    }

    bail!("too many briefs already exist for {date}-{slug} in briefs/")
}

/// Resolve a brief file argument to `(canonical_path, file_name)`, trying `base_dir`
/// (the current directory or `--path`) first, then `root`, then `root/briefs/`.
/// Ensures the resolved file is a `.md` brief directly inside `root/briefs/`.
fn resolve_brief_file(base_dir: &Path, root: &Path, input: &Path) -> Result<(PathBuf, String)> {
    let briefs_dir = root.join("briefs");
    if !briefs_dir.is_dir() {
        bail!("no briefs/ folder in {}", root.display());
    }
    let briefs_canon = std::fs::canonicalize(&briefs_dir)
        .with_context(|| format!("resolving {}", briefs_dir.display()))?;

    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        let from_base = base_dir.join(input);
        let from_root = root.join(input);
        if from_base.exists() || std::fs::symlink_metadata(&from_base).is_ok() {
            from_base
        } else if from_root.exists() || std::fs::symlink_metadata(&from_root).is_ok() {
            from_root
        } else if input.components().count() == 1 {
            briefs_dir.join(input)
        } else {
            from_base
        }
    };

    if !candidate.exists() {
        bail!("{} does not exist", input.display());
    }
    if !candidate.is_file() {
        bail!("{} is not a file", input.display());
    }
    let full = std::fs::canonicalize(&candidate)
        .with_context(|| format!("resolving {}", candidate.display()))?;

    if full.parent() != Some(briefs_canon.as_path()) {
        bail!("{} is not directly inside briefs/", input.display());
    }
    let file_name = full
        .file_name()
        .and_then(|n| n.to_str())
        .context("brief file name is not valid UTF-8")?
        .to_string();
    if !is_brief_filename(&file_name) {
        bail!("{file_name} is not a brief file");
    }

    Ok((full, file_name))
}

/// Move one brief file into `briefs/done/` with a plain rename, resolving `file`
/// relative to `base_dir` first, then `root`, then `root/briefs/`. Never runs git.
pub fn mark_done_from(base_dir: &Path, root: &Path, file: &Path) -> Result<(String, String)> {
    let (src, file_name) = resolve_brief_file(base_dir, root, file)?;
    let done_dir = root.join("briefs/done");
    std::fs::create_dir_all(&done_dir)
        .with_context(|| format!("creating {}", done_dir.display()))?;
    let dst = done_dir.join(&file_name);
    if dst.exists() || std::fs::symlink_metadata(&dst).is_ok() {
        bail!("briefs/done/{file_name} already exists; refusing to overwrite");
    }
    std::fs::rename(&src, &dst)
        .with_context(|| format!("moving briefs/{file_name} to briefs/done/{file_name}"))?;
    Ok((format!("briefs/{file_name}"), format!("briefs/done/{file_name}")))
}

fn origin_default_ref(root: &Path) -> Option<String> {
    let run_git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!s.is_empty()).then_some(s)
    };

    if let Some(head) = run_git(&["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]) {
        return Some(head);
    }
    if let Some(upstream) = run_git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
        .filter(|u| u.starts_with("origin/"))
    {
        return Some(upstream);
    }
    for candidate in ["refs/remotes/origin/main", "refs/remotes/origin/master"] {
        if run_git(&["rev-parse", "--verify", "--quiet", candidate]).is_some() {
            return Some(candidate.to_string());
        }
    }
    None
}

/// True when `rel_path` already exists in the `origin` default branch ref.
fn brief_on_origin(root: &Path, rel_path: &str) -> bool {
    let Some(origin_ref) = origin_default_ref(root) else {
        return false;
    };
    let spec = format!("{origin_ref}:{rel_path}");
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["cat-file", "-e", &spec])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

// ---- control plane HTTP ----

async fn fetch_server_briefs(
    client: &reqwest::Client,
    control_url: &str,
    token: &str,
    repo: &str,
) -> Result<HashMap<String, ServerBrief>, String> {
    let url = format!("{}/v1/briefs", clean_control_url(control_url));
    let resp = client
        .get(&url)
        .query(&[("repo", repo)])
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| fleet::request_error(e, HTTP_TIMEOUT_SECS))?;
    let status = resp.status();
    if !status.is_success() {
        if status == reqwest::StatusCode::NOT_FOUND
            || (status == reqwest::StatusCode::FORBIDDEN && token.starts_with("sfa_"))
        {
            return Err(format!(
                "HTTP {status}: the control plane doesn't support briefs yet; update it and try again"
            ));
        }
        return Err(format!("HTTP {status}"));
    }
    let rows: Vec<ServerBrief> = resp
        .json()
        .await
        .map_err(|e| fleet::request_error(e, HTTP_TIMEOUT_SECS))?;
    Ok(rows.into_iter().map(|r| (r.path.clone(), r)).collect())
}

fn map_list_state(state: &str) -> &'static str {
    match state {
        "queued" => "queued",
        "running" => "running",
        "succeeded" => "ready",
        "failed" => "failed",
        "stopped" => "stopped",
        _ => "local",
    }
}

/// Strip any embedded `user:password@` from `control_url` and trim trailing slashes,
/// so credentials are never printed and reqwest never turns them into Basic auth
/// in place of the Bearer token.
fn clean_control_url(control_url: &str) -> String {
    match reqwest::Url::parse(control_url.trim()) {
        Ok(mut u) => {
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.as_str().trim_end_matches('/').to_string()
        }
        Err(_) => control_url.trim().trim_end_matches('/').to_string(),
    }
}

/// Build the web URL for a run, stripping any embedded `user:password@` from `control_url`.
pub fn run_url(control_url: &str, run_id: &str) -> String {
    format!("{}/#/runs/{run_id}", clean_control_url(control_url))
}

/// Format [`ListOutcome`] as the JSON object printed by `sidefleet brief list --json`.
pub fn format_list_json(outcome: &ListOutcome) -> Value {
    json!({
        "root": outcome.root.display().to_string(),
        "repo": outcome.repo,
        "briefs": outcome.briefs,
        "done": outcome.done,
    })
}

/// Format [`QueueOutcome`] as the JSON object printed by `sidefleet brief queue --json`.
/// Includes `"error"` when the run stopped with an error.
pub fn format_queue_json(outcome: &QueueOutcome) -> Value {
    let mut out = json!({
        "queued": outcome.queued,
        "skipped": outcome.skipped,
    });
    if let Some(ref err) = outcome.error {
        out["error"] = json!(err);
    }
    out
}

// ---- subcommand runners ----

fn run_add(title: &str, path: Option<PathBuf>, date: Option<&str>, json_out: bool) -> Result<bool> {
    let root = fleet::repo_root(path)?;
    let date = match date {
        Some(d) => d.to_string(),
        None => today_local(),
    };
    let (rel_path, created_dir) = add_brief(&root, title, &date)?;
    if created_dir {
        let msg = "No briefs/ folder yet, so I made one. Run `sidefleet init` for the rest of the setup.";
        if json_out {
            eprintln!("{msg}");
        } else {
            println!("{msg}");
        }
    }
    if json_out {
        println!("{}", serde_json::to_string_pretty(&json!({ "path": rel_path }))?);
    } else {
        println!("{rel_path}");
    }
    Ok(true)
}

/// Core implementation of `sidefleet brief list`, separated from stdout printing so tests
/// can inspect structured outcomes directly.
pub async fn list_briefs(root: &Path) -> Result<ListOutcome> {
    let (_, repo) = fleet::repo_identity(root);
    let (local_briefs, done) = discover_briefs(root)?;
    let conn = fleet::connection();
    let mut warning = None;

    let server_map = match (&conn, repo.as_deref()) {
        (Some((control, token)), Some(repo_id)) => {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
                .build()
                .map_err(|e| anyhow::anyhow!(fleet::request_error(e, HTTP_TIMEOUT_SECS)))?;
            match fetch_server_briefs(&client, control, token, repo_id).await {
                Ok(map) => Some((control.clone(), map)),
                Err(reason) => {
                    warning = Some(format!(
                        "Couldn't check the control plane ({reason}); showing local state."
                    ));
                    None
                }
            }
        }
        _ => None,
    };

    let briefs: Vec<ListBriefEntry> = local_briefs
        .into_iter()
        .map(|b| {
            if !b.filled_in {
                return ListBriefEntry {
                    path: b.path,
                    title: b.title,
                    state: "not filled in".into(),
                    run_id: None,
                    url: None,
                };
            }
            match &server_map {
                Some((control, map)) => match map.get(&b.path) {
                    Some(row) => ListBriefEntry {
                        path: b.path,
                        title: b.title,
                        state: map_list_state(&row.state).into(),
                        run_id: Some(row.run_id.clone()),
                        url: Some(run_url(control, &row.run_id)),
                    },
                    None => ListBriefEntry {
                        path: b.path,
                        title: b.title,
                        state: "new".into(),
                        run_id: None,
                        url: None,
                    },
                },
                None => ListBriefEntry {
                    path: b.path,
                    title: b.title,
                    state: "local".into(),
                    run_id: None,
                    url: None,
                },
            }
        })
        .collect();

    Ok(ListOutcome {
        root: root.to_path_buf(),
        repo,
        briefs,
        done,
        warning,
    })
}

async fn run_list(path: Option<PathBuf>, json_out: bool) -> Result<bool> {
    let root = fleet::repo_root(path)?;
    let outcome = list_briefs(&root).await?;
    if let Some(ref warn) = outcome.warning {
        eprintln!("{warn}");
    }

    if json_out {
        println!("{}", serde_json::to_string_pretty(&format_list_json(&outcome))?);
    } else if outcome.briefs.is_empty() {
        println!("No briefs in briefs/.");
        if outcome.done > 0 {
            println!("Done: {} (briefs/done/)", outcome.done);
        }
    } else {
        let path_w = outcome.briefs.iter().map(|e| e.path.len()).max().unwrap_or(10) + 2;
        let state_w = outcome.briefs.iter().map(|e| e.state.len()).max().unwrap_or(8) + 2;
        for e in &outcome.briefs {
            println!("{:<path_w$}{:<state_w$}{}", e.path, e.state, e.title);
        }
        println!("Done: {} (briefs/done/)", outcome.done);
    }

    Ok(true)
}

/// Core implementation of `sidefleet brief queue`, separated from stdout printing so tests
/// can inspect structured outcomes directly.
pub async fn queue_briefs(
    root: &Path,
    opts: &QueueOpts,
    mut on_line: impl FnMut(&str),
) -> Result<QueueOutcome> {
    let (has_origin, repo_identity) = fleet::repo_identity(root);
    let Some(repo) = repo_identity else {
        let msg = if has_origin {
            fleet::LOCAL_ORIGIN_MSG
        } else {
            fleet::NO_ORIGIN_MSG
        };
        return Ok(QueueOutcome {
            ok: false,
            queued: Vec::new(),
            skipped: Vec::new(),
            warnings: Vec::new(),
            error: Some(msg.into()),
        });
    };

    let Some((control_url, token)) = fleet::connection() else {
        return Ok(QueueOutcome {
            ok: false,
            queued: Vec::new(),
            skipped: Vec::new(),
            warnings: Vec::new(),
            error: Some(fleet::NO_CONNECTION_MSG.into()),
        });
    };

    let base_dir = opts.base_dir.as_deref().unwrap_or(root);
    let targets = if opts.files.is_empty() {
        let (all, _) = discover_briefs(root)?;
        all
    } else {
        let mut selected = Vec::with_capacity(opts.files.len());
        for f in &opts.files {
            let (full, file_name) = resolve_brief_file(base_dir, root, f)?;
            selected.push(load_brief(&full, &file_name)?);
        }
        selected.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        selected.dedup_by(|a, b| a.file_name == b.file_name);
        selected
    };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .build()
        .map_err(|e| anyhow::anyhow!(fleet::request_error(e, HTTP_TIMEOUT_SECS)))?;

    let existing = match fetch_server_briefs(&client, &control_url, &token, &repo).await {
        Ok(map) => map,
        Err(reason) => {
            return Ok(QueueOutcome {
                ok: false,
                queued: Vec::new(),
                skipped: Vec::new(),
                warnings: Vec::new(),
                error: Some(format!("Couldn't check existing briefs: {reason}")),
            });
        }
    };

    let mut queued = Vec::new();
    let mut skipped = Vec::new();
    let mut warnings = Vec::new();
    let post_url = format!("{}/v1/runs", clean_control_url(&control_url));

    for brief in targets {
        if !brief.filled_in {
            let reason = "not filled in".to_string();
            on_line(&format!("Skipped {}  ({reason})", brief.path));
            skipped.push(SkippedEntry { path: brief.path, reason });
            continue;
        }

        if let Some(row) = existing.get(&brief.path) {
            match row.state.as_str() {
                "queued" => {
                    let reason = "already queued".to_string();
                    on_line(&format!("Skipped {}  ({reason})", brief.path));
                    skipped.push(SkippedEntry { path: brief.path, reason });
                    continue;
                }
                "running" => {
                    let reason = "already running".to_string();
                    on_line(&format!("Skipped {}  ({reason})", brief.path));
                    skipped.push(SkippedEntry { path: brief.path, reason });
                    continue;
                }
                "succeeded" if !opts.again => {
                    let reason = "already succeeded; pass --again to run it again".to_string();
                    on_line(&format!("Skipped {}  ({reason})", brief.path));
                    skipped.push(SkippedEntry { path: brief.path, reason });
                    continue;
                }
                _ => {}
            }
        }

        let (agent, model, effort) = resolve_agent_settings(opts, &brief.front_matter);
        let task = brief_task(&brief.path, &brief.contents);
        if let Err(reason) = validate_for_queue(
            &brief,
            &task,
            agent,
            model,
            effort,
            opts.permission_mode.as_deref(),
        ) {
            on_line(&format!("Skipped {}  ({reason})", brief.path));
            skipped.push(SkippedEntry { path: brief.path, reason });
            continue;
        }

        if !brief_on_origin(root, &brief.path) {
            warnings.push(format!(
                "Note: {} isn't on origin yet; commit and push it so the agent can move it instead of creating a copy in briefs/done/.",
                brief.path
            ));
        }

        if opts.dry_run {
            let detail = if model.is_empty() {
                agent.to_string()
            } else {
                format!("{agent}, {model}")
            };
            on_line(&format!("Would queue {}  ({detail})", brief.path));
            queued.push(QueuedEntry {
                path: brief.path,
                run_id: None,
                url: None,
            });
            continue;
        }

        let mut body = json!({
            "task": task,
            "agent": agent,
            "model": model,
            "repo": repo,
            "isolation": "worktree",
            "failover": true,
            "brief": {
                "path": brief.path,
                "title": brief.title,
                "sha256": brief.sha256,
            },
        });
        if let Some(effort) = effort {
            body["effort"] = json!(effort);
        }
        if let Some(worker) = opts.worker.as_deref() {
            body["worker_id"] = json!(worker);
        }
        if let Some(pm) = opts.permission_mode.as_deref() {
            body["permission_mode"] = json!(pm);
        }
        if opts.again {
            body["again"] = json!(true);
        }

        let resp = match client
            .post(&post_url)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return Ok(QueueOutcome {
                    ok: false,
                    queued,
                    skipped,
                    warnings,
                    error: Some(format!(
                        "Failed to queue {}: {}",
                        brief.path,
                        fleet::request_error(e, HTTP_TIMEOUT_SECS)
                    )),
                });
            }
        };

        let status = resp.status();
        if status.is_success() {
            let val: Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    return Ok(QueueOutcome {
                        ok: false,
                        queued,
                        skipped,
                        warnings,
                        error: Some(format!(
                            "Failed to read response for {}: {}",
                            brief.path,
                            fleet::request_error(e, HTTP_TIMEOUT_SECS)
                        )),
                    });
                }
            };
            let run_id = val["id"].as_str().unwrap_or_default().to_string();
            let url = run_url(&control_url, &run_id);
            on_line(&format!("Queued {}  {url}", brief.path));
            queued.push(QueuedEntry {
                path: brief.path,
                run_id: Some(run_id),
                url: Some(url),
            });
        } else if status == reqwest::StatusCode::CONFLICT {
            let val: Value = resp.json().await.unwrap_or(Value::Null);
            let reason = val["error"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("already queued")
                .to_string();
            on_line(&format!("Skipped {}  ({reason})", brief.path));
            skipped.push(SkippedEntry { path: brief.path, reason });
        } else {
            let val: Value = resp.json().await.unwrap_or(Value::Null);
            let detail = val["error"]
                .as_str()
                .map_or_else(|| format!("HTTP {status}"), |m| format!("HTTP {status}: {m}"));
            return Ok(QueueOutcome {
                ok: false,
                queued,
                skipped,
                warnings,
                error: Some(format!("Failed to queue {}: {detail}", brief.path)),
            });
        }
    }

    Ok(QueueOutcome {
        ok: true,
        queued,
        skipped,
        warnings,
        error: None,
    })
}

async fn run_queue(path: Option<PathBuf>, mut opts: QueueOpts, json_out: bool) -> Result<bool> {
    let (base, root) = fleet::resolve_base_and_root(path)?;
    opts.base_dir = Some(base);
    let outcome = queue_briefs(&root, &opts, |line| {
        if !json_out {
            println!("{line}");
        }
    })
    .await?;

    for warn in &outcome.warnings {
        eprintln!("{warn}");
    }

    if json_out {
        println!("{}", serde_json::to_string_pretty(&format_queue_json(&outcome))?);
    } else if outcome.ok && outcome.queued.is_empty() && outcome.skipped.is_empty() {
        println!("No briefs in briefs/.");
    }

    if let Some(err) = outcome.error {
        eprintln!("{err}");
    }
    Ok(outcome.ok)
}

fn run_done(file: &Path, path: Option<PathBuf>) -> Result<bool> {
    let (base, root) = fleet::resolve_base_and_root(path)?;
    let (from, to) = mark_done_from(&base, &root, file)?;
    println!("Moved {from} to {to}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::test_env::{EnvGuard, ENV_LOCK};
    use std::sync::{Arc, Mutex};

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git command");
        assert!(status.success(), "git {args:?} failed");
    }

    fn init_git_repo_with_origin(dir: &Path, origin: &str) {
        git(dir, &["init", "-q"]);
        git(dir, &["remote", "add", "origin", origin]);
    }

    #[test]
    fn slug_and_filenames_handle_empty_long_and_collisions_including_done() {
        assert_eq!(brief_slug("Fix the login redirect"), "fix-the-login-redirect");
        assert_eq!(brief_slug("   ---   "), "brief");
        assert_eq!(brief_slug(""), "brief");

        let long = "Implement a very thorough and carefully structured refactoring of the authentication pipeline";
        let slug = brief_slug(long);
        assert!(slug.len() <= 60, "slug too long: {} ({})", slug, slug.len());
        assert!(!slug.ends_with('-'));
        assert_eq!(slug, "implement-a-very-thorough-and-carefully-structured");

        // No dashes at all: hard cut at 60.
        let one_word = "a".repeat(80);
        assert_eq!(brief_slug(&one_word).len(), 60);

        let tmp = tempfile::tempdir().unwrap();
        let (p1, created1) = add_brief(tmp.path(), "Fix login", "2026-12-07").unwrap();
        assert!(created1);
        assert_eq!(p1, "briefs/2026-12-07-fix-login.md");

        let (p2, created2) = add_brief(tmp.path(), "Fix login", "2026-12-07").unwrap();
        assert!(!created2);
        assert_eq!(p2, "briefs/2026-12-07-fix-login-2.md");

        let (p3, _) = add_brief(tmp.path(), "Fix login", "2026-12-07").unwrap();
        assert_eq!(p3, "briefs/2026-12-07-fix-login-3.md");

        // First file was not overwritten.
        std::fs::write(tmp.path().join(&p1), "keep me").unwrap();
        let (p4, _) = add_brief(tmp.path(), "Fix login", "2026-12-07").unwrap();
        assert_eq!(p4, "briefs/2026-12-07-fix-login-4.md");
        assert_eq!(std::fs::read_to_string(tmp.path().join(&p1)).unwrap(), "keep me");

        // A name already in briefs/done/ is also treated as taken.
        let tmp2 = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp2.path().join("briefs/done")).unwrap();
        std::fs::write(tmp2.path().join("briefs/done/2026-12-07-fix-login.md"), "# Brief: Old\n").unwrap();
        let (p_after_done, _) = add_brief(tmp2.path(), "Fix login", "2026-12-07").unwrap();
        assert_eq!(p_after_done, "briefs/2026-12-07-fix-login-2.md");
    }

    #[test]
    fn template_uses_repo_copy_or_builtin_fallback() {
        // Built-in fallback when briefs/TEMPLATE.md is absent.
        let tmp = tempfile::tempdir().unwrap();
        let (p, _) = add_brief(tmp.path(), "Fix the login redirect", "2026-12-07").unwrap();
        let text = std::fs::read_to_string(tmp.path().join(&p)).unwrap();
        assert!(text.starts_with("# Brief: Fix the login redirect\n"));
        assert!(text.contains("## Goal"));
        assert!(text.contains("## How to check"));

        // Custom repo TEMPLATE.md takes precedence.
        let custom = "---\nagent: codex\n---\n# Brief: <short name>\n\n## Goal\n\n## Custom\n";
        std::fs::write(tmp.path().join("briefs/TEMPLATE.md"), custom).unwrap();
        let (p2, _) = add_brief(tmp.path(), "Custom task", "2026-12-07").unwrap();
        let text2 = std::fs::read_to_string(tmp.path().join(&p2)).unwrap();
        assert!(text2.contains("agent: codex\n---\n# Brief: Custom task\n"));
        assert!(text2.contains("## Custom"));
    }

    #[test]
    fn discovery_excludes_readme_template_done_and_uppercase_md_and_extracts_titles() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("briefs/done")).unwrap();
        std::fs::write(tmp.path().join("briefs/README.md"), "# Briefs\n").unwrap();
        std::fs::write(tmp.path().join("briefs/TEMPLATE.md"), "# Brief: <short name>\n").unwrap();
        std::fs::write(tmp.path().join("briefs/2026-12-07-upper.MD"), "# Brief: Upper\n\n## Goal\nIgnored.\n").unwrap();
        std::fs::write(tmp.path().join("briefs/done/.gitkeep"), "").unwrap();
        std::fs::write(tmp.path().join("briefs/done/2026-12-01-old.md"), "# Brief: Old\n").unwrap();
        std::fs::write(tmp.path().join("briefs/done/2026-12-02-older.md"), "# Brief: Older\n").unwrap();

        std::fs::write(
            tmp.path().join("briefs/2026-12-07-alpha.md"),
            "# Brief: Fix the login redirect\n\n## Goal\nRedirect back.\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("briefs/2026-12-07-beta.md"),
            "# Plain Heading\n\n## Goal\nDo it.\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("briefs/2026-12-07-no-heading.md"),
            "## Goal\nJust a body.\n",
        )
        .unwrap();

        let (briefs, done) = discover_briefs(tmp.path()).unwrap();
        assert_eq!(done, 2);
        let paths: Vec<&str> = briefs.iter().map(|b| b.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "briefs/2026-12-07-alpha.md",
                "briefs/2026-12-07-beta.md",
                "briefs/2026-12-07-no-heading.md",
            ]
        );
        assert_eq!(briefs[0].title, "Fix the login redirect");
        assert_eq!(briefs[1].title, "Plain Heading");
        assert_eq!(briefs[2].title, "no-heading");
    }

    #[test]
    fn front_matter_parsed_at_top_and_ignored_elsewhere() {
        let with_fm = "---\nagent: codex\nmodel: gpt-5.5-codex\neffort: high\nextra: ignored\n---\n# Brief: Test\n\n## Goal\nShip it.\n";
        let (fm, body) = parse_front_matter(with_fm);
        assert_eq!(
            fm,
            FrontMatter {
                agent: Some("codex".into()),
                model: Some("gpt-5.5-codex".into()),
                effort: Some("high".into()),
            }
        );
        assert_eq!(body, "# Brief: Test\n\n## Goal\nShip it.\n");

        // Horizontal rule later in the file is not front matter.
        let not_at_top = "# Brief: Test\n\n---\nagent: codex\n---\n";
        let (fm2, body2) = parse_front_matter(not_at_top);
        assert_eq!(fm2, FrontMatter::default());
        assert_eq!(body2, not_at_top);

        // Unclosed front matter is ignored.
        let unclosed = "---\nagent: codex\n# Brief: Test\n";
        let (fm3, body3) = parse_front_matter(unclosed);
        assert_eq!(fm3, FrontMatter::default());
        assert_eq!(body3, unclosed);
    }

    #[test]
    fn filled_in_checks_goal_section() {
        assert!(!is_filled_in("# Brief: Empty\n\n## Goal\n\n## Done looks like\nYes.\n"));
        assert!(!is_filled_in("# Brief: Hint\n\n## Goal\n<write goal here>\n## Done looks like\n"));
        assert!(!is_filled_in("# Brief: Comment\n\n## Goal\n<!-- explain it -->\n## Done looks like\n"));
        assert!(!is_filled_in("# Brief: Multiline\n\n## Goal\n<!--\nstill a comment\n-->\n## Done looks like\n"));
        assert!(is_filled_in("# Brief: Real\n\n## Goal\nRedirect back to the original page.\n"));
        assert!(is_filled_in("---\nagent: codex\n---\n# Brief: Real\n\n## Goal\n<!-- note -->\nRedirect back.\n"));
    }

    #[test]
    fn brief_task_exact_text_and_indentation() {
        let contents = "---\nagent: codex\n---\n# Brief: Fix login\n\n## Goal\nFix it.\n";
        let got = brief_task("briefs/2026-12-07-fix-login.md", contents);
        let want = concat!(
            "Work on the brief in `briefs/2026-12-07-fix-login.md`. Its full text is below.\n",
            "\n",
            "- Do what Goal says. Done looks like is how you know you're finished. Stay away from what Avoid says.\n",
            "- Run everything under How to check, and say what you ran and what it printed.\n",
            "- Read AGENTS.md (or CLAUDE.md) first and follow it.\n",
            "- As the last step of your change, move the brief to `briefs/done/2026-12-07-fix-login.md` (git mv), so\n",
            "  merging this work marks the brief done. If the file isn't in your checkout, create\n",
            "  `briefs/done/2026-12-07-fix-login.md` with the text below. Don't push to the main branch.\n",
            "\n",
            "---- briefs/2026-12-07-fix-login.md ----\n",
            "# Brief: Fix login\n\n## Goal\nFix it.\n"
        );
        assert_eq!(got, want);
    }

    #[test]
    fn resolve_agent_settings_ignores_other_agents_model_and_effort() {
        let claude_fm = FrontMatter {
            agent: Some("claude".into()),
            model: Some("opus".into()),
            effort: Some("max".into()),
        };
        let implicit_claude_fm = FrontMatter {
            agent: None,
            model: Some("opus".into()),
            effort: Some("max".into()),
        };

        // Overriding with another agent drops front matter model and effort.
        let opts = QueueOpts { agent: Some("codex".into()), ..Default::default() };
        assert_eq!(resolve_agent_settings(&opts, &claude_fm), ("codex", "", None));
        assert_eq!(resolve_agent_settings(&opts, &implicit_claude_fm), ("codex", "", None));

        // Same agent keeps front matter model and effort; explicit flags still override.
        let same = QueueOpts { agent: Some("claude".into()), ..Default::default() };
        assert_eq!(resolve_agent_settings(&same, &claude_fm), ("claude", "opus", Some("max")));

        let override_all = QueueOpts {
            agent: Some("codex".into()),
            model: Some("gpt-5.5-codex".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_agent_settings(&override_all, &claude_fm),
            ("codex", "gpt-5.5-codex", Some("high"))
        );
    }

    #[test]
    fn run_url_strips_embedded_credentials() {
        assert_eq!(
            run_url("http://user:hunter2@127.0.0.1:7373/", "abc"),
            "http://127.0.0.1:7373/#/runs/abc"
        );
        assert_eq!(
            run_url("https://me:secret@app.example.com/sf/", "abc"),
            "https://app.example.com/sf/#/runs/abc"
        );
        assert_eq!(
            run_url("http://127.0.0.1:7373", "abc"),
            "http://127.0.0.1:7373/#/runs/abc"
        );
    }

    #[test]
    fn validate_for_queue_catches_server_limits_and_bad_front_matter() {
        let ok_brief = LocalBrief {
            path: "briefs/2026-12-07-ok.md".into(),
            file_name: "2026-12-07-ok.md".into(),
            title: "OK".into(),
            filled_in: true,
            front_matter: FrontMatter::default(),
            contents: String::new(),
            sha256: String::new(),
        };
        assert!(validate_for_queue(&ok_brief, "task", "claude", "sonnet", Some("high"), Some("acceptEdits")).is_ok());

        // Overlong title (> 300 chars).
        let mut long_title = ok_brief.clone();
        long_title.title = "x".repeat(301);
        assert!(validate_for_queue(&long_title, "task", "claude", "sonnet", None, None).is_err());

        // Oversized task (> MAX_TASK_BYTES).
        let huge = "a".repeat(sidefleet_server::routes::MAX_TASK_BYTES + 1);
        assert!(validate_for_queue(&ok_brief, &huge, "claude", "sonnet", None, None).is_err());

        // Invalid model / effort / agent / ask-with-codex.
        assert!(validate_for_queue(&ok_brief, "task", "bogus", "sonnet", None, None).is_err());
        assert!(validate_for_queue(&ok_brief, "task", "claude", "gpt-9", None, None).is_err());
        assert!(validate_for_queue(&ok_brief, "task", "codex", "", Some("max"), None).is_err());
        assert!(validate_for_queue(&ok_brief, "task", "codex", "", None, Some("ask")).is_err());
    }

    #[test]
    fn done_moves_file_resolves_from_base_dir_and_refuses_to_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir_all(root.join("briefs")).unwrap();
        std::fs::create_dir_all(root.join("sub/briefs")).unwrap();
        std::fs::write(root.join("briefs/2026-12-07-fix.md"), "# Brief: Fix\n").unwrap();
        std::fs::write(root.join("briefs/2026-12-07-sub.md"), "# Brief: Sub\n").unwrap();
        std::fs::write(root.join("sub/briefs/2026-12-07-sub.md"), "# Brief: Local sub\n").unwrap();

        // From briefs/, `./2026-12-07-fix.md` resolves and moves.
        let (from, to) = mark_done_from(&root.join("briefs"), &root, Path::new("./2026-12-07-fix.md")).unwrap();
        assert_eq!(from, "briefs/2026-12-07-fix.md");
        assert_eq!(to, "briefs/done/2026-12-07-fix.md");
        assert!(!root.join("briefs/2026-12-07-fix.md").exists());
        assert!(root.join("briefs/done/2026-12-07-fix.md").is_file());

        // Refuses to overwrite an existing file in done/.
        std::fs::write(root.join("briefs/2026-12-07-fix.md"), "# Brief: New copy\n").unwrap();
        let err = mark_done_from(&root, &root, Path::new("briefs/2026-12-07-fix.md")).unwrap_err();
        assert!(err.to_string().contains("already exists"));
        assert_eq!(
            std::fs::read_to_string(root.join("briefs/done/2026-12-07-fix.md")).unwrap(),
            "# Brief: Fix\n"
        );

        // From a subfolder that has its own briefs/x.md, `briefs/x.md` must NOT silently pick root's copy.
        let err = mark_done_from(&root.join("sub"), &root, Path::new("briefs/2026-12-07-sub.md")).unwrap_err();
        assert!(err.to_string().contains("not directly inside briefs/"), "{err}");
        assert!(root.join("briefs/2026-12-07-sub.md").is_file());

        // From a subfolder, `../briefs/x.md` resolves to root's briefs/.
        let (from2, to2) = mark_done_from(&root.join("sub"), &root, Path::new("../briefs/2026-12-07-sub.md")).unwrap();
        assert_eq!(from2, "briefs/2026-12-07-sub.md");
        assert_eq!(to2, "briefs/done/2026-12-07-sub.md");
    }

    #[tokio::test]
    async fn queue_and_list_end_to_end_with_fake_control_plane() {
        use axum::{
            extract::{Query, State},
            http::{HeaderMap, StatusCode},
            routing::{get, post},
            Json, Router,
        };

        let _lock = ENV_LOCK.lock().await;

        #[derive(Clone, Default)]
        struct FakeState {
            briefs: Arc<Mutex<Vec<Value>>>,
            posts: Arc<Mutex<Vec<Value>>>,
            auth_headers: Arc<Mutex<Vec<String>>>,
            briefs_queries: Arc<Mutex<Vec<Option<String>>>>,
            conflict_paths: Arc<Mutex<Vec<String>>>,
            fail_paths: Arc<Mutex<Vec<String>>>,
            briefs_status: Arc<Mutex<Option<StatusCode>>>,
        }

        let state = FakeState::default();
        let app = Router::new()
            .route(
                "/v1/briefs",
                get(
                    |State(st): State<FakeState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                        if let Some(a) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                            st.auth_headers.lock().unwrap().push(a.to_string());
                        }
                        st.briefs_queries.lock().unwrap().push(q.get("repo").cloned());
                        if let Some(code) = *st.briefs_status.lock().unwrap() {
                            return (code, Json(json!({ "error": "nope" })));
                        }
                        (StatusCode::OK, Json(Value::Array(st.briefs.lock().unwrap().clone())))
                    },
                ),
            )
            .route(
                "/v1/runs",
                post(
                    |State(st): State<FakeState>, headers: HeaderMap, Json(body): Json<Value>| async move {
                        if let Some(a) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                            st.auth_headers.lock().unwrap().push(a.to_string());
                        }
                        let path = body["brief"]["path"].as_str().unwrap_or("").to_string();
                        if st.conflict_paths.lock().unwrap().contains(&path) {
                            return (
                                StatusCode::CONFLICT,
                                Json(json!({ "error": "this brief is already queued", "run_id": "00000000-0000-0000-0000-000000000099" })),
                            );
                        }
                        if st.fail_paths.lock().unwrap().contains(&path) {
                            return (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                Json(json!({ "error": "boom" })),
                            );
                        }
                        st.posts.lock().unwrap().push(body);
                        let idx = st.posts.lock().unwrap().len();
                        (
                            StatusCode::ACCEPTED,
                            Json(json!({ "id": format!("00000000-0000-0000-0000-00000000000{idx}"), "status": "queued" })),
                        )
                    },
                ),
            )
            .with_state(state.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_url = format!("http://{addr}");
        let server_url_with_creds = format!("http://me:hunter2@{addr}");
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let repo_dir = tempfile::tempdir().unwrap();
        init_git_repo_with_origin(repo_dir.path(), "git@github.com:acme/demo.git");
        std::fs::create_dir_all(repo_dir.path().join("briefs/done")).unwrap();
        std::fs::write(repo_dir.path().join("briefs/done/2026-11-30-old.md"), "# Brief: Old\n").unwrap();

        let empty_brief = "# Brief: Empty\n\n## Goal\n<describe goal>\n";
        let queued_brief = "# Brief: Already queued\n\n## Goal\nQueued already.\n";
        let running_brief = "# Brief: Already running\n\n## Goal\nRunning already.\n";
        let done_brief = "# Brief: Already succeeded\n\n## Goal\nSucceeded already.\n";
        let failed_brief = "# Brief: Failed earlier\n\n## Goal\nTry again.\n";
        let stopped_brief = "# Brief: Stopped earlier\n\n## Goal\nTry stopped again.\n";
        let conflict_brief = "# Brief: Race conflict\n\n## Goal\nQueued elsewhere.\n";
        let bad_fm_brief = "---\nagent: bogus\n---\n# Brief: Bad agent\n\n## Goal\nHas typo.\n";
        let bad_name_brief = "# Brief: Bad path\n\n## Goal\nHas dots.\n";
        let new_brief = "---\nagent: codex\nmodel: gpt-5.5-codex\neffort: high\n---\n# Brief: Fix login\n\n## Goal\nRedirect after sign-in.\n";

        std::fs::write(repo_dir.path().join("briefs/2026-12-01-empty.md"), empty_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-02-queued.md"), queued_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-03-running.md"), running_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-04-succeeded.md"), done_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-05-failed.md"), failed_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-05-stopped.md"), stopped_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-06-conflict.md"), conflict_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-06-zbad-agent.md"), bad_fm_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-06-zbad..name.md"), bad_name_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-07-new.md"), new_brief).unwrap();

        *state.briefs.lock().unwrap() = vec![
            json!({"path": "briefs/2026-12-02-queued.md", "run_id": "r1", "state": "queued"}),
            json!({"path": "briefs/2026-12-03-running.md", "run_id": "r2", "state": "running"}),
            json!({"path": "briefs/2026-12-04-succeeded.md", "run_id": "r3", "state": "succeeded"}),
            json!({"path": "briefs/2026-12-05-failed.md", "run_id": "r4", "state": "failed"}),
            json!({"path": "briefs/2026-12-05-stopped.md", "run_id": "r5", "state": "stopped"}),
        ];
        state.conflict_paths.lock().unwrap().push("briefs/2026-12-06-conflict.md".into());

        let cfg_dir = tempfile::tempdir().unwrap();
        let cfg_str = cfg_dir.path().to_string_lossy().to_string();
        let secret_token = "sfa_super_secret_token_never_printed";

        // 1. No origin remote returns ok=false with init's exact message and error in JSON.
        {
            let no_origin = tempfile::tempdir().unwrap();
            git(no_origin.path(), &["init", "-q"]);
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let out = queue_briefs(no_origin.path(), &QueueOpts::default(), |_| {}).await.unwrap();
            assert!(!out.ok);
            assert_eq!(out.error.as_deref(), Some(fleet::NO_ORIGIN_MSG));
            let j = format_queue_json(&out);
            assert_eq!(j["error"], fleet::NO_ORIGIN_MSG);
        }

        // 2. Missing token returns Ok(false) through `run()` (exit 1) and puts error in JSON.
        {
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", None),
            ]);
            let ok = run(BriefCmd::Queue {
                files: vec![],
                path: Some(repo_dir.path().to_path_buf()),
                agent: None,
                model: None,
                effort: None,
                worker: None,
                permission_mode: None,
                again: false,
                dry_run: false,
                json: true,
            })
            .await
            .unwrap();
            assert!(!ok, "missing token must exit 1");

            let out = queue_briefs(repo_dir.path(), &QueueOpts::default(), |_| {}).await.unwrap();
            assert!(!out.ok);
            assert_eq!(out.error.as_deref(), Some(fleet::NO_CONNECTION_MSG));
            let j = format_queue_json(&out);
            assert_eq!(j["error"], fleet::NO_CONNECTION_MSG);
        }

        // 3. `brief list` without connection falls back to local / not filled in.
        {
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", None),
                ("SIDEFLEET_API_TOKEN", None),
            ]);
            let listed = list_briefs(repo_dir.path()).await.unwrap();
            assert_eq!(listed.done, 1);
            assert_eq!(listed.repo.as_deref(), Some("github.com/acme/demo"));
            assert!(listed.warning.is_none());
            let by_path: HashMap<&str, &ListBriefEntry> =
                listed.briefs.iter().map(|b| (b.path.as_str(), b)).collect();
            assert_eq!(by_path["briefs/2026-12-01-empty.md"].state, "not filled in");
            assert_eq!(by_path["briefs/2026-12-07-new.md"].state, "local");
            assert_eq!(by_path["briefs/2026-12-07-new.md"].run_id, None);
        }

        // 4. `brief list` with connection maps every state, sends ?repo=, strips URL creds, and formats JSON.
        {
            state.briefs_queries.lock().unwrap().clear();
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url_with_creds)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let listed = list_briefs(repo_dir.path()).await.unwrap();
            assert!(listed.warning.is_none());
            assert_eq!(
                *state.briefs_queries.lock().unwrap(),
                vec![Some("github.com/acme/demo".to_string())]
            );
            let by_path: HashMap<&str, &ListBriefEntry> =
                listed.briefs.iter().map(|b| (b.path.as_str(), b)).collect();
            assert_eq!(by_path["briefs/2026-12-01-empty.md"].state, "not filled in");
            assert_eq!(by_path["briefs/2026-12-02-queued.md"].state, "queued");
            assert_eq!(by_path["briefs/2026-12-03-running.md"].state, "running");
            assert_eq!(by_path["briefs/2026-12-04-succeeded.md"].state, "ready");
            assert_eq!(by_path["briefs/2026-12-05-failed.md"].state, "failed");
            assert_eq!(by_path["briefs/2026-12-05-stopped.md"].state, "stopped");
            assert_eq!(by_path["briefs/2026-12-07-new.md"].state, "new");
            let url = by_path["briefs/2026-12-04-succeeded.md"].url.as_deref().unwrap();
            assert_eq!(url, format!("{server_url}/#/runs/r3"));
            assert!(!url.contains("hunter2"));

            let j = format_list_json(&listed);
            assert_eq!(j["repo"], "github.com/acme/demo");
            assert_eq!(j["done"], 1);
            assert_eq!(j["briefs"].as_array().unwrap().len(), listed.briefs.len());
            assert!(!j.to_string().contains(secret_token));
            assert!(!j.to_string().contains("hunter2"));
        }

        // 5. Older control plane (403 with sfa_ token, or 404) gives an update hint.
        for code in [StatusCode::NOT_FOUND, StatusCode::FORBIDDEN] {
            *state.briefs_status.lock().unwrap() = Some(code);
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let out = queue_briefs(repo_dir.path(), &QueueOpts::default(), |_| {}).await.unwrap();
            assert!(!out.ok);
            let err = out.error.unwrap();
            assert!(err.contains("update it"), "{code}: {err}");
            assert!(!err.contains(secret_token));

            let listed = list_briefs(repo_dir.path()).await.unwrap();
            let warn = listed.warning.unwrap();
            assert!(warn.contains("update it"), "{code}: {warn}");
            assert!(!warn.contains(secret_token));
        }
        *state.briefs_status.lock().unwrap() = None;

        // 6. Dry run sends no POSTs, skips invalid briefs cleanly, and warns about briefs not on origin.
        {
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let opts = QueueOpts { dry_run: true, ..Default::default() };
            let out = queue_briefs(repo_dir.path(), &opts, |_| {}).await.unwrap();
            assert!(out.ok);
            assert!(state.posts.lock().unwrap().is_empty(), "dry-run must send no POST");
            let queued_paths: Vec<&str> = out.queued.iter().map(|q| q.path.as_str()).collect();
            assert_eq!(
                queued_paths,
                [
                    "briefs/2026-12-05-failed.md",
                    "briefs/2026-12-05-stopped.md",
                    "briefs/2026-12-06-conflict.md",
                    "briefs/2026-12-07-new.md",
                ]
            );
            assert!(!out.warnings.is_empty(), "should warn about briefs not on origin");
        }

        // 7. Real queue: skips invalid/empty/queued/running/succeeded; 409 is a skip; queues failed, stopped, new;
        //    never leaks token or URL password in lines, warnings, or JSON.
        {
            state.briefs_queries.lock().unwrap().clear();
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url_with_creds)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let mut printed = Vec::new();
            let opts = QueueOpts {
                worker: Some("mac-mini".into()),
                permission_mode: Some("acceptEdits".into()),
                ..Default::default()
            };
            let out = queue_briefs(repo_dir.path(), &opts, |l| printed.push(l.to_string())).await.unwrap();
            assert!(out.ok, "{:?}", out.error);
            assert_eq!(
                *state.briefs_queries.lock().unwrap(),
                vec![Some("github.com/acme/demo".to_string())]
            );
            let json_text = format_queue_json(&out).to_string();
            for text in printed.iter().chain(&out.warnings).chain(std::iter::once(&json_text)) {
                assert!(!text.contains(secret_token), "token leaked: {text}");
                assert!(!text.contains("hunter2"), "password leaked: {text}");
            }

            let queued_paths: Vec<&str> = out.queued.iter().map(|q| q.path.as_str()).collect();
            assert_eq!(
                queued_paths,
                [
                    "briefs/2026-12-05-failed.md",
                    "briefs/2026-12-05-stopped.md",
                    "briefs/2026-12-07-new.md",
                ]
            );
            assert!(out.queued[0].url.as_deref().unwrap().starts_with(&format!("{server_url}/#/runs/")));

            let skipped_paths: Vec<&str> = out.skipped.iter().map(|s| s.path.as_str()).collect();
            assert_eq!(
                skipped_paths,
                [
                    "briefs/2026-12-01-empty.md",
                    "briefs/2026-12-02-queued.md",
                    "briefs/2026-12-03-running.md",
                    "briefs/2026-12-04-succeeded.md",
                    "briefs/2026-12-06-conflict.md",
                    "briefs/2026-12-06-zbad-agent.md",
                    "briefs/2026-12-06-zbad..name.md",
                ]
            );

            let posts = state.posts.lock().unwrap().clone();
            assert_eq!(posts.len(), 3);
            let auths = state.auth_headers.lock().unwrap().clone();
            assert!(!auths.is_empty());
            assert!(auths.iter().all(|h| h == &format!("Bearer {secret_token}")));
            assert_eq!(posts[0]["agent"], "claude");
            assert_eq!(posts[0]["model"], "sonnet");
            assert_eq!(posts[0]["repo"], "github.com/acme/demo");
            assert_eq!(posts[0]["isolation"], "worktree");
            assert_eq!(posts[0]["failover"], true);
            assert_eq!(posts[0]["worker_id"], "mac-mini");
            assert_eq!(posts[0]["permission_mode"], "acceptEdits");
            assert_eq!(posts[0]["brief"]["path"], "briefs/2026-12-05-failed.md");
            assert_eq!(posts[0]["brief"]["title"], "Failed earlier");
            assert_eq!(posts[0]["brief"]["sha256"], sha256_hex_bytes(failed_brief.as_bytes()));

            // Third post: new_brief uses front matter (codex, gpt-5.5-codex, high).
            assert_eq!(posts[2]["agent"], "codex");
            assert_eq!(posts[2]["model"], "gpt-5.5-codex");
            assert_eq!(posts[2]["effort"], "high");
            assert_eq!(posts[2]["brief"]["path"], "briefs/2026-12-07-new.md");
            assert_eq!(posts[2]["brief"]["title"], "Fix login");
            assert_eq!(posts[2]["brief"]["sha256"], sha256_hex_bytes(new_brief.as_bytes()));
            assert!(!posts[2]["task"].as_str().unwrap().contains("agent: codex"));
            assert!(posts[2]["task"].as_str().unwrap().contains("briefs/done/2026-12-07-new.md"));
        }

        // 8. CLI flags override front matter; --agent drops the other agent's model & effort.
        {
            state.posts.lock().unwrap().clear();
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let opts = QueueOpts {
                files: vec![PathBuf::from("briefs/2026-12-07-new.md")],
                agent: Some("claude".into()),
                ..Default::default()
            };
            let out = queue_briefs(repo_dir.path(), &opts, |_| {}).await.unwrap();
            assert!(out.ok, "{:?}", out.error);
            let posts = state.posts.lock().unwrap().clone();
            assert_eq!(posts.len(), 1);
            assert_eq!(posts[0]["agent"], "claude");
            assert_eq!(posts[0]["model"], "sonnet");
            assert!(posts[0].get("effort").is_none());
        }

        // 9. --again queues the succeeded brief and sends again: true.
        {
            state.posts.lock().unwrap().clear();
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let opts = QueueOpts {
                files: vec![PathBuf::from("briefs/2026-12-04-succeeded.md")],
                again: true,
                ..Default::default()
            };
            let out = queue_briefs(repo_dir.path(), &opts, |_| {}).await.unwrap();
            assert!(out.ok);
            assert_eq!(out.queued.len(), 1);
            let posts = state.posts.lock().unwrap().clone();
            assert_eq!(posts.len(), 1);
            assert_eq!(posts[0]["again"], true);
            assert_eq!(posts[0]["brief"]["path"], "briefs/2026-12-04-succeeded.md");
        }

        // 10. Non-409 HTTP error after one success stops the command and preserves what was queued.
        {
            state.posts.lock().unwrap().clear();
            state.fail_paths.lock().unwrap().push("briefs/2026-12-07-new.md".into());
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let opts = QueueOpts {
                files: vec![
                    PathBuf::from("briefs/2026-12-05-failed.md"),
                    PathBuf::from("briefs/2026-12-07-new.md"),
                ],
                ..Default::default()
            };
            let out = queue_briefs(repo_dir.path(), &opts, |_| {}).await.unwrap();
            assert!(!out.ok);
            assert_eq!(out.queued.len(), 1);
            assert_eq!(out.queued[0].path, "briefs/2026-12-05-failed.md");
            let j = format_queue_json(&out);
            assert_eq!(j["queued"].as_array().unwrap().len(), 1);
            assert!(j["error"].as_str().unwrap().contains("boom"));
            state.fail_paths.lock().unwrap().clear();
        }

        // 11. A brief already present on origin/main produces no warning.
        {
            let pushed_repo = tempfile::tempdir().unwrap();
            init_git_repo_with_origin(pushed_repo.path(), "git@github.com:acme/demo.git");
            git(pushed_repo.path(), &["config", "user.email", "test@example.com"]);
            git(pushed_repo.path(), &["config", "user.name", "Test"]);
            std::fs::create_dir_all(pushed_repo.path().join("briefs")).unwrap();
            std::fs::write(
                pushed_repo.path().join("briefs/2026-12-07-pushed.md"),
                "# Brief: Pushed\n\n## Goal\nAlready on origin.\n",
            )
            .unwrap();
            git(pushed_repo.path(), &["add", "briefs/2026-12-07-pushed.md"]);
            git(pushed_repo.path(), &["commit", "-q", "-m", "add brief"]);
            git(pushed_repo.path(), &["update-ref", "refs/remotes/origin/main", "HEAD"]);
            git(
                pushed_repo.path(),
                &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"],
            );

            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let opts = QueueOpts { dry_run: true, ..Default::default() };
            let out = queue_briefs(pushed_repo.path(), &opts, |_| {}).await.unwrap();
            assert!(out.ok);
            assert!(out.warnings.is_empty(), "unexpected warnings: {:?}", out.warnings);
        }

        // 12. Connection error never prints token or URL password.
        {
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some("http://me:hunter2@127.0.0.1:9")),
                ("SIDEFLEET_API_TOKEN", Some(secret_token)),
            ]);
            let out = queue_briefs(repo_dir.path(), &QueueOpts::default(), |_| {}).await.unwrap();
            assert!(!out.ok);
            let err = out.error.unwrap();
            assert!(!err.contains(secret_token), "{err}");
            assert!(!err.contains("hunter2"), "{err}");
        }

        server_task.abort();
    }
}
