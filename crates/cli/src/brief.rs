//! `sidefleet brief`: manage markdown task briefs in `briefs/` and queue them on
//! your Sidefleet machines.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::fleet;

const HTTP_TIMEOUT_SECS: u64 = 15;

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
#[derive(Debug, Clone, Serialize)]
pub struct ListBriefEntry {
    pub path: String,
    pub title: String,
    pub state: String,
    pub run_id: Option<String>,
    pub url: Option<String>,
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
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".MD"))
        .unwrap_or(file_name);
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
        "Work on the brief in `{path}`. Its full text is below.\n\
\n\
- Do what Goal says. Done looks like is how you know you're finished. Stay away from what Avoid says.\n\
- Run everything under How to check, and say what you ran and what it printed.\n\
- Read AGENTS.md (or CLAUDE.md) first and follow it.\n\
- As the last step of your change, move the brief to `briefs/done/{file_name}` (git mv), so\n\
  merging this work marks the brief done. Don't push to the main branch.\n\
\n\
---- {path} ----\n\
{body}"
    )
}

/// Lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_brief_filename(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("md"))
        && !name.eq_ignore_ascii_case("README.md")
        && !name.eq_ignore_ascii_case("TEMPLATE.md")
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
                    && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))
                    && !e.file_name().eq_ignore_ascii_case("README.md")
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

    for n in 1..=99u32 {
        let name = if n == 1 {
            format!("{date}-{slug}.md")
        } else {
            format!("{date}-{slug}-{n}.md")
        };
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

/// Resolve a brief file argument to `(canonical_path, file_name)`, ensuring it is a
/// markdown brief file directly inside `root/briefs/`.
fn resolve_brief_file(root: &Path, input: &Path) -> Result<(PathBuf, String)> {
    let briefs_dir = root.join("briefs");
    if !briefs_dir.is_dir() {
        bail!("no briefs/ folder in {}", root.display());
    }
    let briefs_canon = std::fs::canonicalize(&briefs_dir)
        .with_context(|| format!("resolving {}", briefs_dir.display()))?;

    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        let from_root = root.join(input);
        if from_root.exists() {
            from_root
        } else if input.components().count() == 1 {
            briefs_dir.join(input)
        } else {
            from_root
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

/// Move one brief file into `briefs/done/` with a plain rename. Never runs git.
pub fn mark_done(root: &Path, file: &Path) -> Result<(String, String)> {
    let (src, file_name) = resolve_brief_file(root, file)?;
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

// ---- control plane HTTP ----

async fn fetch_server_briefs(
    client: &reqwest::Client,
    control_url: &str,
    token: &str,
    repo: &str,
) -> Result<HashMap<String, ServerBrief>, String> {
    let url = format!("{}/v1/briefs", control_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .query(&[("repo", repo)])
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| fleet::request_error(e, HTTP_TIMEOUT_SECS))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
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

fn run_url(control_url: &str, run_id: &str) -> String {
    format!("{}/#/runs/{run_id}", control_url.trim_end_matches('/'))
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

async fn run_list(path: Option<PathBuf>, json_out: bool) -> Result<bool> {
    let root = fleet::repo_root(path)?;
    let (_, repo) = fleet::repo_identity(&root);
    let (local_briefs, done) = discover_briefs(&root)?;
    let conn = fleet::connection();

    let server_map = match (&conn, repo.as_deref()) {
        (Some((control, token)), Some(repo_id)) => {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
                .build()
                .map_err(|e| anyhow::anyhow!(fleet::request_error(e, HTTP_TIMEOUT_SECS)))?;
            match fetch_server_briefs(&client, control, token, repo_id).await {
                Ok(map) => Some((control.clone(), map)),
                Err(reason) => {
                    eprintln!("Couldn't check the control plane ({reason}); showing local state.");
                    None
                }
            }
        }
        _ => None,
    };

    let entries: Vec<ListBriefEntry> = local_briefs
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

    if json_out {
        let out = json!({
            "root": root.display().to_string(),
            "repo": repo,
            "briefs": entries,
            "done": done,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else if entries.is_empty() {
        println!("No briefs in briefs/.");
        if done > 0 {
            println!("Done: {done} (briefs/done/)");
        }
    } else {
        let path_w = entries.iter().map(|e| e.path.len()).max().unwrap_or(10) + 2;
        let state_w = entries.iter().map(|e| e.state.len()).max().unwrap_or(8) + 2;
        for e in &entries {
            println!("{:<path_w$}{:<state_w$}{}", e.path, e.state, e.title);
        }
        println!("Done: {done} (briefs/done/)");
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
            error: Some(msg.into()),
        });
    };

    let Some((control_url, token)) = fleet::connection() else {
        return Ok(QueueOutcome {
            ok: false,
            queued: Vec::new(),
            skipped: Vec::new(),
            error: Some(fleet::NO_CONNECTION_MSG.into()),
        });
    };

    let targets = if opts.files.is_empty() {
        let (all, _) = discover_briefs(root)?;
        all
    } else {
        let mut selected = Vec::with_capacity(opts.files.len());
        for f in &opts.files {
            let (full, file_name) = resolve_brief_file(root, f)?;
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
                error: Some(format!("Couldn't check existing briefs: {reason}")),
            });
        }
    };

    let mut queued = Vec::new();
    let mut skipped = Vec::new();
    let post_url = format!("{}/v1/runs", control_url.trim_end_matches('/'));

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

        let agent = opts
            .agent
            .as_deref()
            .or(brief.front_matter.agent.as_deref())
            .unwrap_or("claude");
        let model = opts
            .model
            .as_deref()
            .or(brief.front_matter.model.as_deref())
            .unwrap_or(if agent == "claude" { "sonnet" } else { "" });
        let effort = opts
            .effort
            .as_deref()
            .or(brief.front_matter.effort.as_deref());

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
            "task": brief_task(&brief.path, &brief.contents),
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
                error: Some(format!("Failed to queue {}: {detail}", brief.path)),
            });
        }
    }

    Ok(QueueOutcome {
        ok: true,
        queued,
        skipped,
        error: None,
    })
}

async fn run_queue(path: Option<PathBuf>, opts: QueueOpts, json_out: bool) -> Result<bool> {
    let root = fleet::repo_root(path)?;
    let outcome = queue_briefs(&root, &opts, |line| {
        if !json_out {
            println!("{line}");
        }
    })
    .await?;

    if json_out {
        if outcome.ok || !outcome.queued.is_empty() || !outcome.skipped.is_empty() {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "queued": outcome.queued,
                    "skipped": outcome.skipped,
                }))?
            );
        }
    } else if outcome.ok && outcome.queued.is_empty() && outcome.skipped.is_empty() {
        println!("No briefs in briefs/.");
    }

    if let Some(err) = outcome.error {
        eprintln!("{err}");
    }
    Ok(outcome.ok)
}

fn run_done(file: &Path, path: Option<PathBuf>) -> Result<bool> {
    let root = fleet::repo_root(path)?;
    let (from, to) = mark_done(&root, file)?;
    println!("Moved {from} to {to}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::test_env::{EnvGuard, ENV_LOCK};
    use std::process::Command;
    use std::sync::{Arc, Mutex};

    fn init_git_repo_with_origin(dir: &Path, origin: &str) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["init", "-q"])
            .status()
            .expect("git init");
        assert!(status.success());
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["remote", "add", "origin", origin])
            .status()
            .expect("git remote add");
        assert!(status.success());
    }

    #[test]
    fn slug_and_filenames_handle_empty_long_and_collisions() {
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
    fn discovery_excludes_readme_template_and_done_and_extracts_titles() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("briefs/done")).unwrap();
        std::fs::write(tmp.path().join("briefs/README.md"), "# Briefs\n").unwrap();
        std::fs::write(tmp.path().join("briefs/TEMPLATE.md"), "# Brief: <short name>\n").unwrap();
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
    fn brief_task_includes_path_move_step_and_body_without_front_matter() {
        let contents = "---\nagent: codex\n---\n# Brief: Fix login\n\n## Goal\nFix it.\n";
        let task = brief_task("briefs/2026-12-07-fix-login.md", contents);
        assert!(task.contains("Work on the brief in `briefs/2026-12-07-fix-login.md`."));
        assert!(task.contains("move the brief to `briefs/done/2026-12-07-fix-login.md` (git mv)"));
        assert!(task.contains("---- briefs/2026-12-07-fix-login.md ----\n# Brief: Fix login\n\n## Goal\nFix it.\n"));
        assert!(!task.contains("agent: codex"));
    }

    #[test]
    fn done_moves_file_and_refuses_to_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("briefs")).unwrap();
        std::fs::write(tmp.path().join("briefs/2026-12-07-fix.md"), "# Brief: Fix\n").unwrap();

        let (from, to) = mark_done(tmp.path(), Path::new("briefs/2026-12-07-fix.md")).unwrap();
        assert_eq!(from, "briefs/2026-12-07-fix.md");
        assert_eq!(to, "briefs/done/2026-12-07-fix.md");
        assert!(!tmp.path().join("briefs/2026-12-07-fix.md").exists());
        assert!(tmp.path().join("briefs/done/2026-12-07-fix.md").is_file());

        // Refuses to overwrite an existing file in done/.
        std::fs::write(tmp.path().join("briefs/2026-12-07-fix.md"), "# Brief: New copy\n").unwrap();
        let err = mark_done(tmp.path(), Path::new("briefs/2026-12-07-fix.md")).unwrap_err();
        assert!(err.to_string().contains("already exists"));
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("briefs/done/2026-12-07-fix.md")).unwrap(),
            "# Brief: Fix\n"
        );
    }

    #[tokio::test]
    async fn queue_talks_to_control_plane_skips_correctly_and_never_prints_token() {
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
            conflict_paths: Arc<Mutex<Vec<String>>>,
        }

        let state = FakeState::default();
        let app = Router::new()
            .route(
                "/v1/briefs",
                get(
                    |State(st): State<FakeState>, headers: HeaderMap, Query(_q): Query<HashMap<String, String>>| async move {
                        if let Some(a) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                            st.auth_headers.lock().unwrap().push(a.to_string());
                        }
                        Json(st.briefs.lock().unwrap().clone())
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
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let repo_dir = tempfile::tempdir().unwrap();
        init_git_repo_with_origin(repo_dir.path(), "git@github.com:acme/demo.git");
        std::fs::create_dir_all(repo_dir.path().join("briefs")).unwrap();

        let empty_brief = "# Brief: Empty\n\n## Goal\n<describe goal>\n";
        let queued_brief = "# Brief: Already queued\n\n## Goal\nQueued already.\n";
        let running_brief = "# Brief: Already running\n\n## Goal\nRunning already.\n";
        let done_brief = "# Brief: Already succeeded\n\n## Goal\nSucceeded already.\n";
        let failed_brief = "# Brief: Failed earlier\n\n## Goal\nTry again.\n";
        let conflict_brief = "# Brief: Race conflict\n\n## Goal\nQueued elsewhere.\n";
        let new_brief = "---\nagent: codex\nmodel: gpt-5.5-codex\neffort: high\n---\n# Brief: Fix login\n\n## Goal\nRedirect after sign-in.\n";

        std::fs::write(repo_dir.path().join("briefs/2026-12-01-empty.md"), empty_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-02-queued.md"), queued_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-03-running.md"), running_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-04-succeeded.md"), done_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-05-failed.md"), failed_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-06-conflict.md"), conflict_brief).unwrap();
        std::fs::write(repo_dir.path().join("briefs/2026-12-07-new.md"), new_brief).unwrap();

        *state.briefs.lock().unwrap() = vec![
            json!({"path": "briefs/2026-12-02-queued.md", "run_id": "r1", "state": "queued"}),
            json!({"path": "briefs/2026-12-03-running.md", "run_id": "r2", "state": "running"}),
            json!({"path": "briefs/2026-12-04-succeeded.md", "run_id": "r3", "state": "succeeded"}),
            json!({"path": "briefs/2026-12-05-failed.md", "run_id": "r4", "state": "failed"}),
        ];
        state.conflict_paths.lock().unwrap().push("briefs/2026-12-06-conflict.md".into());

        let cfg_dir = tempfile::tempdir().unwrap();
        let cfg_str = cfg_dir.path().to_string_lossy().to_string();

        // 1. Missing token gives the exact message and ok=false without printing any token.
        {
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
                ("SIDEFLEET_API_TOKEN", None),
            ]);
            let out = queue_briefs(repo_dir.path(), &QueueOpts::default(), |_| {}).await.unwrap();
            assert!(!out.ok);
            assert_eq!(out.error.as_deref(), Some(fleet::NO_CONNECTION_MSG));
        }

        // 2. Dry run sends no POSTs.
        let secret_token = "sfa_super_secret_token_never_printed";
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
                    "briefs/2026-12-06-conflict.md",
                    "briefs/2026-12-07-new.md",
                ]
            );
        }

        // 3. Real queue: skips empty/queued/running/succeeded; 409 is a skip; queues failed and new with right body.
        {
            let _guard = EnvGuard::set(&[
                ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
                ("SIDEFLEET_CONTROL_URL", Some(&server_url)),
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
            for line in &printed {
                assert!(!line.contains(secret_token), "token leaked: {line}");
            }

            let queued_paths: Vec<&str> = out.queued.iter().map(|q| q.path.as_str()).collect();
            assert_eq!(queued_paths, ["briefs/2026-12-05-failed.md", "briefs/2026-12-07-new.md"]);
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
                ]
            );

            let posts = state.posts.lock().unwrap().clone();
            assert_eq!(posts.len(), 2);
            let auths = state.auth_headers.lock().unwrap().clone();
            assert!(!auths.is_empty());
            assert!(auths.iter().all(|h| h == &format!("Bearer {secret_token}")));
            // First post: failed_brief uses defaults (claude, sonnet).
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

            // Second post: new_brief uses front matter (codex, gpt-5.5-codex, high).
            assert_eq!(posts[1]["agent"], "codex");
            assert_eq!(posts[1]["model"], "gpt-5.5-codex");
            assert_eq!(posts[1]["effort"], "high");
            assert_eq!(posts[1]["brief"]["path"], "briefs/2026-12-07-new.md");
            assert_eq!(posts[1]["brief"]["title"], "Fix login");
            assert_eq!(posts[1]["brief"]["sha256"], sha256_hex_bytes(new_brief.as_bytes()));
            assert!(!posts[1]["task"].as_str().unwrap().contains("agent: codex"));
            assert!(posts[1]["task"].as_str().unwrap().contains("briefs/done/2026-12-07-new.md"));
        }

        // 4. --again queues the succeeded brief and sends again: true.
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

        // 5. Connection error never prints token or URL password.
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
