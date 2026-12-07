//! `sidefleet init`: scaffold an agent workspace (`AGENTS.md`, `CLAUDE.md`, `brain/`,
//! `skills/`, `evals/`, `briefs/`) in a repo without touching existing files, and check
//! whether this machine's Sidefleet worker (and optionally the fleet) can see it.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Result};
use clap::ValueEnum;
use serde_json::{json, Value};

use super::{expand_home, up, worker_env_path};

/// Default worker repo scan depth (`sidefleet run --scan-depth`).
const DEFAULT_SCAN_DEPTH: usize = 3;

const TPL_AGENTS_MD: &str = include_str!("../templates/init/AGENTS.md");
const TPL_CLAUDE_MD: &str = include_str!("../templates/init/CLAUDE.md");
const TPL_BRAIN_README: &str = include_str!("../templates/init/brain/README.md");
const TPL_BRAIN_ME: &str = include_str!("../templates/init/brain/me.md");
const TPL_BRAIN_VOICE: &str = include_str!("../templates/init/brain/voice.md");
const TPL_BRAIN_FACTS: &str = include_str!("../templates/init/brain/facts.md");
const TPL_BRAIN_DECISIONS: &str = include_str!("../templates/init/brain/decisions.md");
const TPL_BRAIN_TASTE: &str = include_str!("../templates/init/brain/taste.md");
const TPL_BRAIN_INBOX: &str = include_str!("../templates/init/brain/inbox.md");
const TPL_BRAIN_PEOPLE_README: &str = include_str!("../templates/init/brain/people/README.md");
const TPL_BRAIN_PROJECT: &str = include_str!("../templates/init/brain/projects/project.md");
const TPL_SKILLS_README: &str = include_str!("../templates/init/skills/README.md");
const TPL_EXAMPLE_SKILL: &str = include_str!("../templates/init/skills/example-skill/SKILL.md");
const TPL_EVALS_README: &str = include_str!("../templates/init/evals/README.md");
const TPL_EXAMPLE_EVAL_GRADER: &str = include_str!("../templates/init/evals/example-eval/grader.md");
const TPL_EXAMPLE_EVAL_CASE: &str = include_str!("../templates/init/evals/example-eval/cases/001-example.md");
const TPL_EXAMPLE_EVAL_GITKEEP: &str = include_str!("../templates/init/evals/example-eval/results/.gitkeep");
const TPL_BRIEFS_README: &str = include_str!("../templates/init/briefs/README.md");
const TPL_BRIEFS_TEMPLATE: &str = include_str!("../templates/init/briefs/TEMPLATE.md");
const TPL_BRIEFS_DONE_GITKEEP: &str = include_str!("../templates/init/briefs/done/.gitkeep");

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AgentFile {
    /// Put rules in AGENTS.md and link to it from CLAUDE.md (`@AGENTS.md`).
    Both,
    /// Write AGENTS.md only.
    Agents,
    /// Put rules in CLAUDE.md and write no AGENTS.md.
    Claude,
}

/// Raw CLI options passed from `Cmd::Init`.
pub struct InitCli {
    pub path: Option<PathBuf>,
    pub yes: bool,
    pub name: Option<String>,
    pub project: Option<String>,
    pub agent_file: Option<AgentFile>,
    pub minimal: bool,
    pub no_examples: bool,
    pub dry_run: bool,
    pub no_fleet_check: bool,
    pub json: bool,
}

/// Resolved options used by `plan`.
#[derive(Debug, Clone)]
pub struct PlanOpts {
    pub name: String,
    pub project: String,
    /// The person named the project, rather than it being taken from the folder.
    pub project_given: bool,
    pub project_slug: String,
    pub date: String,
    pub agent_file: AgentFile,
    pub minimal: bool,
    pub no_examples: bool,
}

/// A planned file operation, produced without modifying disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Create { path: PathBuf, content: String },
    Skip { path: PathBuf },
    Append { path: PathBuf, content: String },
    Error { path: PathBuf, message: String },
}

/// Outcome of applying (or dry-running) a plan.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub created: Vec<String>,
    pub skipped: Vec<String>,
    pub appended: Vec<String>,
    pub errors: Vec<PathError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathError {
    pub path: String,
    pub message: String,
}

/// Local worker and optional remote fleet reachability for the repo.
#[derive(Debug, Clone)]
pub struct FleetReport {
    /// False when there's no `origin`; an `origin` that is a local path has no identity either.
    pub has_origin: bool,
    pub repo_identity: Option<String>,
    pub worker: WorkerCoverage,
    pub remote: RemoteCheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerCoverage {
    NotConnected,
    /// The folder isn't in a git checkout, which is all a worker looks for.
    NoCheckout,
    Included { repos_display: String, depth: usize },
    TooDeep { repos_display: String, depth: usize, suggested_repos: String },
    /// In a place the scan doesn't enter: a hidden or build folder, or another checkout.
    Skipped { repos_display: String, suggested_repos: String },
    Outside { repos_display: String, suggested_repos: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCheck {
    Skipped,
    Machines(Vec<OnlineMachine>),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineMachine {
    pub name: String,
    pub agents: Vec<String>,
}

/// Run `sidefleet init`. Returns `Ok(true)` for exit code 0, `Ok(false)` for exit code 1
/// after printing per-path errors, or `Err` on fatal setup errors (such as a missing path).
pub async fn run(cli: InitCli) -> Result<bool> {
    let raw_root = match cli.path {
        Some(p) => p,
        None => std::env::current_dir()?,
    };
    if !raw_root.exists() {
        bail!("{} does not exist", raw_root.display());
    }
    if !raw_root.is_dir() {
        bail!("{} is not a directory", raw_root.display());
    }
    let root = std::fs::canonicalize(&raw_root).unwrap_or(raw_root);
    let default_project = default_project_name(&root);
    let interactive = !cli.yes && !cli.json && io::stdin().is_terminal();

    let name = match cli.name {
        Some(n) => n,
        None if interactive => prompt_line("Your name [ ]: ")?,
        None => String::new(),
    };
    let project = match cli.project {
        Some(p) => p.trim().to_string(),
        None if interactive => prompt_line(&format!("Project name [{default_project}]: "))?,
        None => String::new(),
    };
    let project_given = !project.is_empty();
    let project = if project_given { project } else { default_project };
    let agent_file = match cli.agent_file {
        Some(af) => af,
        None if interactive => prompt_agent_file()?,
        None => AgentFile::Both,
    };

    let opts = PlanOpts {
        name,
        project_slug: project_slug(&project),
        project,
        project_given,
        date: today_local(),
        agent_file,
        minimal: cli.minimal,
        no_examples: cli.no_examples,
    };

    let actions = plan(&opts, &root);
    let report = if cli.dry_run {
        report_from_plan(&actions)
    } else {
        apply(&actions, &root)
    };
    let is_git = checkout_root(&root).is_some();
    let fleet = if cli.no_fleet_check {
        None
    } else {
        Some(fleet_report(&root).await)
    };

    if cli.json {
        let out = format_json(&root, cli.dry_run, is_git, &report, fleet.as_ref());
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else if cli.dry_run {
        print!("{}", format_dry_run(&root, is_git, &actions, fleet.as_ref()));
    } else {
        print!("{}", format_text(&root, is_git, &report, fleet.as_ref()));
    }

    Ok(report.errors.is_empty())
}

fn today_local() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn default_project_name(root: &Path) -> String {
    root.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("project")
        .to_string()
}

/// Lowercase, non `[a-z0-9-]` replaced with `-`, repeated dashes squeezed and trimmed.
/// Falls back to `"project"` when empty.
pub fn project_slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for ch in name.to_ascii_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "project".into()
    } else {
        out
    }
}

fn prompt_line(label: &str) -> Result<String> {
    print!("{label}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn prompt_agent_file() -> Result<AgentFile> {
    let label = "Agent rules file: both AGENTS.md and CLAUDE.md, AGENTS.md only, or CLAUDE.md only [both]: ";
    loop {
        print!("{label}");
        io::stdout().flush()?;
        let mut line = String::new();
        let n = io::stdin().read_line(&mut line)?;
        if n == 0 {
            return Ok(AgentFile::Both);
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "" | "both" => return Ok(AgentFile::Both),
            "agents" | "agents.md" => return Ok(AgentFile::Agents),
            "claude" | "claude.md" => return Ok(AgentFile::Claude),
            _ => println!("Please enter both, agents, or claude."),
        }
    }
}

fn render(template: &str, opts: &PlanOpts) -> String {
    template
        .replace("{{name}}", &opts.name)
        .replace("{{project}}", &opts.project)
        .replace("{{project_slug}}", &opts.project_slug)
        .replace("{{date}}", &opts.date)
}

/// What to append to the existing `CLAUDE.md` at `path` so it reads `AGENTS.md` too. None
/// when it mentions it already, and for anything but a plain text file: a symlink may lead
/// to rules shared with other repos.
fn claude_md_addition(path: &Path) -> Option<&'static str> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let existing = std::fs::read_to_string(path).ok()?;
    if existing.contains("AGENTS.md") {
        return None;
    }
    Some(if existing.is_empty() || existing.ends_with('\n') { "\n@AGENTS.md\n" } else { "\n\n@AGENTS.md\n" })
}

/// Whether `brain/projects/` already has a page for some project.
fn has_project_page(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root.join("brain/projects")) else { return false };
    entries.filter_map(|e| e.ok()).any(|e| {
        let path = e.path();
        path.extension().is_some_and(|x| x.eq_ignore_ascii_case("md")) && !e.file_name().eq_ignore_ascii_case("README.md") && path.is_file()
    })
}

fn rel_display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// All candidate files (relative path, rendered content) for `opts`, in output order.
fn desired_files(opts: &PlanOpts) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    match opts.agent_file {
        AgentFile::Both => {
            files.push((PathBuf::from("AGENTS.md"), render(TPL_AGENTS_MD, opts)));
            files.push((PathBuf::from("CLAUDE.md"), TPL_CLAUDE_MD.to_string()));
        }
        AgentFile::Agents => {
            files.push((PathBuf::from("AGENTS.md"), render(TPL_AGENTS_MD, opts)));
        }
        AgentFile::Claude => {
            files.push((PathBuf::from("CLAUDE.md"), render(TPL_AGENTS_MD, opts)));
        }
    }

    files.push((PathBuf::from("brain/README.md"), render(TPL_BRAIN_README, opts)));
    files.push((PathBuf::from("brain/me.md"), render(TPL_BRAIN_ME, opts)));
    files.push((PathBuf::from("brain/voice.md"), render(TPL_BRAIN_VOICE, opts)));
    files.push((PathBuf::from("brain/facts.md"), render(TPL_BRAIN_FACTS, opts)));
    files.push((PathBuf::from("brain/decisions.md"), render(TPL_BRAIN_DECISIONS, opts)));
    files.push((PathBuf::from("brain/taste.md"), render(TPL_BRAIN_TASTE, opts)));
    files.push((PathBuf::from("brain/inbox.md"), render(TPL_BRAIN_INBOX, opts)));
    files.push((PathBuf::from("brain/people/README.md"), render(TPL_BRAIN_PEOPLE_README, opts)));
    files.push((
        PathBuf::from(format!("brain/projects/{}.md", opts.project_slug)),
        render(TPL_BRAIN_PROJECT, opts),
    ));

    if !opts.minimal {
        files.push((PathBuf::from("skills/README.md"), render(TPL_SKILLS_README, opts)));
        if !opts.no_examples {
            files.push((PathBuf::from("skills/example-skill/SKILL.md"), render(TPL_EXAMPLE_SKILL, opts)));
        }

        files.push((PathBuf::from("evals/README.md"), render(TPL_EVALS_README, opts)));
        if !opts.no_examples {
            files.push((PathBuf::from("evals/example-eval/grader.md"), render(TPL_EXAMPLE_EVAL_GRADER, opts)));
            files.push((PathBuf::from("evals/example-eval/cases/001-example.md"), render(TPL_EXAMPLE_EVAL_CASE, opts)));
            files.push((PathBuf::from("evals/example-eval/results/.gitkeep"), TPL_EXAMPLE_EVAL_GITKEEP.to_string()));
        }

        files.push((PathBuf::from("briefs/README.md"), render(TPL_BRIEFS_README, opts)));
        if !opts.no_examples {
            files.push((PathBuf::from("briefs/TEMPLATE.md"), render(TPL_BRIEFS_TEMPLATE, opts)));
            files.push((PathBuf::from("briefs/done/.gitkeep"), TPL_BRIEFS_DONE_GITKEEP.to_string()));
        }
    }

    files
}

/// First ancestor folder of `rel` that exists on disk as a non-directory (file or broken symlink).
fn blocking_ancestor(root: &Path, rel: &Path) -> Option<PathBuf> {
    let parent = rel.parent()?;
    let mut cur = PathBuf::new();
    for comp in parent.components() {
        cur.push(comp);
        let full = root.join(&cur);
        match std::fs::metadata(&full) {
            Ok(meta) if !meta.is_dir() => return Some(cur),
            Ok(_) => {}
            Err(_) if std::fs::symlink_metadata(&full).is_ok() => return Some(cur),
            Err(_) => {}
        }
    }
    None
}

/// Decide create, skip, append or error for each target path under `root`.
/// Does not create or modify any file on disk.
pub fn plan(opts: &PlanOpts, root: &Path) -> Vec<Action> {
    let agents_existed = std::fs::symlink_metadata(root.join("AGENTS.md")).is_ok();
    let mut actions = Vec::new();
    let mut reported_bad_dirs: HashSet<PathBuf> = HashSet::new();

    for (rel, content) in desired_files(opts) {
        if let Some(bad_dir) = blocking_ancestor(root, &rel) {
            if reported_bad_dirs.insert(bad_dir.clone()) {
                actions.push(Action::Error {
                    path: bad_dir,
                    message: "exists as a file, expected a directory".into(),
                });
            }
            continue;
        }

        let full = root.join(&rel);
        let meta = std::fs::metadata(&full);
        let exists = meta.is_ok() || std::fs::symlink_metadata(&full).is_ok();

        if meta.as_ref().is_ok_and(|m| m.is_dir()) {
            actions.push(Action::Error {
                path: rel,
                message: "exists as a directory, expected a file".into(),
            });
            continue;
        }

        // An earlier run may have made this repo's page under another name: don't add a second.
        if !exists && !opts.project_given && rel.starts_with("brain/projects") && has_project_page(root) {
            continue;
        }

        if !exists {
            actions.push(Action::Create { path: rel, content });
            continue;
        }
        let may_append = rel == Path::new("CLAUDE.md") && opts.agent_file == AgentFile::Both && !agents_existed;
        match may_append.then(|| claude_md_addition(&full)).flatten() {
            Some(addition) => actions.push(Action::Append { path: rel, content: addition.into() }),
            None => actions.push(Action::Skip { path: rel }),
        }
    }

    actions
}

fn report_from_plan(actions: &[Action]) -> Report {
    let mut report = Report::default();
    for action in actions {
        match action {
            Action::Create { path, .. } => report.created.push(rel_display(path)),
            Action::Skip { path } => report.skipped.push(rel_display(path)),
            Action::Append { path, .. } => report.appended.push(rel_display(path)),
            Action::Error { path, message } => report.errors.push(PathError {
                path: rel_display(path),
                message: message.clone(),
            }),
        }
    }
    report
}

/// Apply `actions` under `root`. Never overwrites or truncates an existing file.
pub fn apply(actions: &[Action], root: &Path) -> Report {
    let mut report = Report::default();
    for action in actions {
        match action {
            Action::Create { path, content } => {
                let full = root.join(path);
                if let Some(parent) = full.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        report.errors.push(PathError {
                            path: rel_display(path),
                            message: e.to_string(),
                        });
                        continue;
                    }
                }
                let res = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&full)
                    .and_then(|mut f| f.write_all(content.as_bytes()));
                match res {
                    Ok(()) => report.created.push(rel_display(path)),
                    // Something else made it since the plan: it's theirs.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && !full.is_dir() => report.skipped.push(rel_display(path)),
                    Err(e) => report.errors.push(PathError {
                        path: rel_display(path),
                        message: e.to_string(),
                    }),
                }
            }
            Action::Skip { path } => {
                report.skipped.push(rel_display(path));
            }
            Action::Append { path, content } => {
                let full = root.join(path);
                let res = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&full)
                    .and_then(|mut f| f.write_all(content.as_bytes()));
                match res {
                    Ok(()) => report.appended.push(rel_display(path)),
                    Err(e) => report.errors.push(PathError {
                        path: rel_display(path),
                        message: e.to_string(),
                    }),
                }
            }
            Action::Error { path, message } => {
                report.errors.push(PathError {
                    path: rel_display(path),
                    message: message.clone(),
                });
            }
        }
    }
    report
}

// ---- Sidefleet connection check ----

/// The top of the git checkout `dir` is in.
fn checkout_root(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|d| d.join(".git").exists())
}

fn origin_remote_url(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "--get", "remote.origin.url"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!url.is_empty()).then_some(url)
}

fn parse_env_file(contents: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

fn tilde_display(p: &Path) -> String {
    let s = up::tilde(p);
    if s == "~/" {
        "~".into()
    } else {
        s
    }
}

fn check_worker_coverage(worker_env: &HashMap<String, String>, repo_root: &Path) -> WorkerCoverage {
    let raw_repos = worker_env
        .get("SIDEFLEET_REPOS")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("~");
    let expanded = expand_home(raw_repos);
    let repos_canon = std::fs::canonicalize(&expanded).unwrap_or_else(|_| expanded.clone());
    let repo_canon = std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let repos_display = tilde_display(&expanded);
    // A scan stops at the first checkout it meets, so a parent that is one wouldn't do.
    let suggested_repos = tilde_display(repo_canon.parent().filter(|p| !p.join(".git").exists()).unwrap_or(&repo_canon));

    let Ok(rel) = repo_canon.strip_prefix(&repos_canon) else {
        return WorkerCoverage::Outside { repos_display, suggested_repos };
    };
    let depth = rel.components().count();
    let in_skipped_folder = rel.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        name.starts_with('.') || sidefleet_worker::detect::SKIP_DIRS.contains(&&*name)
    });
    let in_other_checkout = repo_canon.ancestors().skip(1).take(depth).any(|d| d.join(".git").exists());
    if in_skipped_folder || in_other_checkout {
        WorkerCoverage::Skipped { repos_display, suggested_repos }
    } else if depth > DEFAULT_SCAN_DEPTH {
        WorkerCoverage::TooDeep { repos_display, depth, suggested_repos }
    } else {
        WorkerCoverage::Included { repos_display, depth }
    }
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn agents_from_value(agents_val: &Value) -> Vec<String> {
    let pairs = [
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("opencode", "opencode"),
        ("antigravity", "Antigravity"),
    ];
    pairs
        .iter()
        .filter(|(k, _)| agents_val.get(*k).is_some_and(|v| !v.is_null()))
        .map(|(_, label)| (*label).to_string())
        .collect()
}

fn parse_online_machines(val: &Value, repo_id: &str) -> Result<Vec<OnlineMachine>, String> {
    let workers = val
        .as_array()
        .ok_or_else(|| "unexpected response format".to_string())?;
    let mut machines = Vec::new();
    for w in workers {
        if !w["online"].as_bool().unwrap_or(false) {
            continue;
        }
        let has_repo = w["capabilities"]["repos"]
            .as_array()
            .is_some_and(|repos| repos.iter().any(|r| r["id"].as_str() == Some(repo_id)));
        if !has_repo {
            continue;
        }
        let name = w["display_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| w["id"].as_str())
            .unwrap_or("unknown")
            .to_string();
        let agents = agents_from_value(&w["capabilities"]["agents"]);
        machines.push(OnlineMachine { name, agents });
    }
    Ok(machines)
}

/// Why the fleet check failed, without the address, which may hold a password.
fn request_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "the control plane didn't answer within 5 seconds".into()
    } else if e.is_connect() {
        "couldn't reach the control plane".into()
    } else if e.is_builder() {
        "the control plane's address or the API token isn't valid".into()
    } else if e.is_decode() {
        "invalid JSON response".into()
    } else {
        e.without_url().to_string()
    }
}

async fn check_remote_fleet(control_url: &str, token: &str, repo_id: &str) -> RemoteCheck {
    let client = match reqwest::Client::builder().timeout(Duration::from_secs(5)).build() {
        Ok(c) => c,
        Err(e) => return RemoteCheck::Error(request_error(e)),
    };
    let url = format!("{}/v1/workers", control_url.trim_end_matches('/'));
    let resp = match client.get(&url).bearer_auth(token).send().await {
        Ok(r) => r,
        Err(e) => return RemoteCheck::Error(request_error(e)),
    };
    if !resp.status().is_success() {
        return RemoteCheck::Error(format!("HTTP {}", resp.status()));
    }
    let val: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => return RemoteCheck::Error(request_error(e)),
    };
    match parse_online_machines(&val, repo_id) {
        Ok(machines) => RemoteCheck::Machines(machines),
        Err(msg) => RemoteCheck::Error(msg),
    }
}

/// Inspect repo identity, local worker settings, and optionally online fleet machines.
pub async fn fleet_report(root: &Path) -> FleetReport {
    let checkout = checkout_root(root);
    let origin = checkout.and_then(origin_remote_url);
    let repo_identity = origin.as_deref().and_then(sidefleet_worker::detect::identity_for);

    let env_path = worker_env_path();
    let worker_env = if env_path.exists() {
        std::fs::read_to_string(&env_path).ok().map(|s| parse_env_file(&s))
    } else {
        None
    };

    let worker = match (&worker_env, checkout) {
        (None, _) => WorkerCoverage::NotConnected,
        (Some(_), None) => WorkerCoverage::NoCheckout,
        (Some(vars), Some(checkout)) => check_worker_coverage(vars, checkout),
    };

    let control_url = env_nonempty("SIDEFLEET_CONTROL_URL").or_else(|| {
        worker_env
            .as_ref()
            .and_then(|vars| vars.get("SIDEFLEET_CONTROL"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let api_token = env_nonempty("SIDEFLEET_API_TOKEN");

    let remote = match (api_token.as_deref(), control_url.as_deref(), repo_identity.as_deref()) {
        (Some(token), Some(url), Some(id)) => check_remote_fleet(url, token, id).await,
        _ => RemoteCheck::Skipped,
    };

    FleetReport { has_origin: origin.is_some(), repo_identity, worker, remote }
}

// ---- formatting ----

fn look_there_instead(repos: &str, suggested: &str) -> String {
    format!("  Run `sidefleet connect --repos {suggested}` so it looks there (instead of {repos}) and picks it up.")
}

fn format_fleet_lines(fleet: &FleetReport) -> Vec<String> {
    let mut lines = Vec::new();
    match &fleet.repo_identity {
        Some(id) => lines.push(format!("  This repo: {id}")),
        None if fleet.has_origin => lines.push("  The `origin` remote isn't on a git host, so Sidefleet machines can't match this repo across machines.".into()),
        None => lines.push(
            "  No `origin` remote yet, so Sidefleet machines can't match this repo across machines. Add one with `git remote add origin <url>`."
                .into(),
        ),
    }
    match &fleet.worker {
        WorkerCoverage::NotConnected => {
            lines.push(
                "  This machine isn't connected to Sidefleet. Run `sidefleet up` to try it on this machine, or `sidefleet connect --control <url>` to join your fleet."
                    .into(),
            );
        }
        WorkerCoverage::Included { repos_display, .. } => {
            lines.push(format!(
                "  This machine's worker looks in {repos_display} ({DEFAULT_SCAN_DEPTH} levels), which includes this repo."
            ));
            lines.push("  It will offer this repo on the Machines page after its next scan.".into());
        }
        WorkerCoverage::NoCheckout => lines.push("  This machine's worker only finds git checkouts. Run `git init` here first.".into()),
        WorkerCoverage::TooDeep { repos_display, depth, suggested_repos } => {
            lines.push(format!("  This machine's worker looks in {repos_display} ({DEFAULT_SCAN_DEPTH} levels), but this repo is {depth} levels deep."));
            lines.push(look_there_instead(repos_display, suggested_repos));
        }
        WorkerCoverage::Skipped { repos_display, suggested_repos } => {
            lines.push(format!(
                "  This machine's worker looks in {repos_display}, but skips hidden folders, build folders and checkouts inside another one, so it won't see this repo."
            ));
            lines.push(look_there_instead(repos_display, suggested_repos));
        }
        WorkerCoverage::Outside { repos_display, suggested_repos } => {
            lines.push(format!("  This machine's worker looks in {repos_display} ({DEFAULT_SCAN_DEPTH} levels), which does not include this repo."));
            lines.push(look_there_instead(repos_display, suggested_repos));
        }
    }
    match &fleet.remote {
        RemoteCheck::Skipped => {}
        RemoteCheck::Error(reason) => {
            lines.push(format!("  Couldn't check your fleet: {reason}"));
        }
        RemoteCheck::Machines(machines) if machines.is_empty() => {
            lines.push("  No online machines in your fleet have this repo yet.".into());
        }
        RemoteCheck::Machines(machines) => {
            lines.push("  Online machines with this repo:".into());
            for m in machines {
                if m.agents.is_empty() {
                    lines.push(format!("    {} (no agents)", m.name));
                } else {
                    lines.push(format!("    {} ({})", m.name, m.agents.join(", ")));
                }
            }
        }
    }
    lines
}

/// The files and top folders this run wrote to, for `git add`. Files left alone stay out,
/// so the person's own edits to them aren't staged by accident.
fn git_add_targets(report: &Report) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for path in report.created.iter().chain(&report.appended) {
        let top = path.split('/').next().unwrap_or(path);
        if !parts.contains(&top) {
            parts.push(top);
        }
    }
    parts.join(" ")
}

/// What to do after this run, leaving out steps for files it didn't write.
fn next_steps(is_git: bool, report: &Report) -> Vec<String> {
    let created = |p: &str| report.created.iter().any(|c| c == p);
    let mut steps = Vec::new();
    if created("brain/me.md") || created("brain/voice.md") {
        steps.push("Fill in brain/me.md and brain/voice.md (5 minutes).".to_string());
    }
    if created("briefs/TEMPLATE.md") {
        steps.push("Write your first brief from briefs/TEMPLATE.md.".to_string());
    }
    let targets = git_add_targets(report);
    if is_git && !targets.is_empty() {
        steps.push(format!("Commit the new files: git add {targets}"));
    }
    steps
}

fn format_dry_run(root: &Path, is_git: bool, actions: &[Action], fleet: Option<&FleetReport>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Dry run in {} (no files written)", root.display());
    if !is_git {
        let _ = writeln!(out, "Warning: this folder is not a git checkout. Sidefleet machines only run tasks in git checkouts.");
    }
    out.push('\n');
    let width = actions
        .iter()
        .map(|a| match a {
            Action::Create { path, .. }
            | Action::Skip { path }
            | Action::Append { path, .. }
            | Action::Error { path, .. } => rel_display(path).len(),
        })
        .max()
        .unwrap_or(10)
        + 2;
    for action in actions {
        match action {
            Action::Create { path, .. } => {
                let _ = writeln!(out, "  {:<width$}create", rel_display(path));
            }
            Action::Skip { path } => {
                let _ = writeln!(out, "  {:<width$}skip (exists)", rel_display(path));
            }
            Action::Append { path, .. } => {
                let _ = writeln!(out, "  {:<width$}append", rel_display(path));
            }
            Action::Error { path, message } => {
                let _ = writeln!(out, "  {:<width$}error ({message})", rel_display(path));
            }
        }
    }
    if let Some(f) = fleet {
        out.push_str("\nSidefleet machines\n");
        for line in format_fleet_lines(f) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

fn format_text(
    root: &Path,
    is_git: bool,
    report: &Report,
    fleet: Option<&FleetReport>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Set up an agent workspace in {}", root.display());
    if !is_git {
        let _ = writeln!(out, "Warning: this folder is not a git checkout. Sidefleet machines only run tasks in git checkouts.");
    }

    if report.created.is_empty() && report.appended.is_empty() && report.errors.is_empty() {
        out.push_str("\nEverything was already there.\n");
    }

    if !report.created.is_empty() {
        let _ = writeln!(out, "\nCreated ({})", report.created.len());
        for p in &report.created {
            let _ = writeln!(out, "  {p}");
        }
    }

    if !report.appended.is_empty() {
        let _ = writeln!(out, "\nAdded to ({})", report.appended.len());
        for p in &report.appended {
            let _ = writeln!(out, "  {p}  linked @AGENTS.md");
        }
    }

    if !report.skipped.is_empty() {
        let _ = writeln!(out, "\nLeft alone ({})", report.skipped.len());
        let width = report.skipped.iter().map(String::len).max().unwrap_or(10) + 2;
        for p in &report.skipped {
            let _ = writeln!(out, "  {p:<width$}already there");
        }
    }

    if !report.errors.is_empty() {
        let _ = writeln!(out, "\nErrors ({})", report.errors.len());
        for e in &report.errors {
            let _ = writeln!(out, "  {}: {}", e.path, e.message);
        }
    }

    if let Some(f) = fleet {
        out.push_str("\nSidefleet machines\n");
        for line in format_fleet_lines(f) {
            out.push_str(&line);
            out.push('\n');
        }
    }

    let steps = next_steps(is_git, report);
    if !steps.is_empty() {
        out.push_str("\nNext\n");
        for (i, step) in steps.iter().enumerate() {
            let _ = writeln!(out, "  {}. {step}", i + 1);
        }
    }

    out
}

fn format_json(
    root: &Path,
    dry_run: bool,
    is_git: bool,
    report: &Report,
    fleet: Option<&FleetReport>,
) -> Value {
    let errors: Vec<Value> = report
        .errors
        .iter()
        .map(|e| json!({ "path": e.path, "message": e.message }))
        .collect();
    let fleet_val = fleet.map(|f| {
        let worker = match &f.worker {
            WorkerCoverage::NotConnected => json!({ "status": "not_connected" }),
            WorkerCoverage::NoCheckout => json!({ "status": "no_checkout" }),
            WorkerCoverage::Skipped { repos_display, suggested_repos } => json!({
                "status": "skipped",
                "repos": repos_display,
                "suggested_repos": suggested_repos,
            }),
            WorkerCoverage::Included { repos_display, depth } => json!({
                "status": "included",
                "repos": repos_display,
                "depth": depth,
            }),
            WorkerCoverage::TooDeep {
                repos_display,
                depth,
                suggested_repos,
            } => json!({
                "status": "too_deep",
                "repos": repos_display,
                "depth": depth,
                "suggested_repos": suggested_repos,
            }),
            WorkerCoverage::Outside {
                repos_display,
                suggested_repos,
            } => json!({
                "status": "outside",
                "repos": repos_display,
                "suggested_repos": suggested_repos,
            }),
        };
        let (online_machines, fleet_error) = match &f.remote {
            RemoteCheck::Skipped => (Value::Null, Value::Null),
            RemoteCheck::Machines(list) => (
                json!(list.iter().map(|m| json!({ "name": m.name, "agents": m.agents })).collect::<Vec<_>>()),
                Value::Null,
            ),
            RemoteCheck::Error(e) => (Value::Null, json!(e)),
        };
        json!({
            "repo_identity": f.repo_identity,
            "worker": worker,
            "online_machines": online_machines,
            "fleet_error": fleet_error,
        })
    });

    json!({
        "root": root.display().to_string(),
        "dry_run": dry_run,
        "is_git_checkout": is_git,
        "created": report.created,
        "skipped": report.skipped,
        "appended": report.appended,
        "errors": errors,
        "fleet": fleet_val,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::time::SystemTime;

    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct EnvGuard {
        saved: Vec<(String, Option<std::ffi::OsString>)>,
    }

    impl EnvGuard {
        fn set(pairs: &[(&str, Option<&str>)]) -> Self {
            let mut saved = Vec::new();
            for (k, v) in pairs {
                saved.push(((*k).to_string(), std::env::var_os(k)));
                match v {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
            Self { saved }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, prev) in &self.saved {
                match prev {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    fn default_opts(project: &str) -> PlanOpts {
        PlanOpts {
            name: String::new(),
            project_slug: project_slug(project),
            project: project.to_string(),
            project_given: false,
            date: "2026-12-06".into(),
            agent_file: AgentFile::Both,
            minimal: false,
            no_examples: false,
        }
    }

    fn collect_files(root: &Path) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (Vec<u8>, SystemTime)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let rel = rel_display(path.strip_prefix(root).unwrap());
                    let bytes = std::fs::read(&path).unwrap();
                    let mtime = entry.metadata().unwrap().modified().unwrap();
                    out.insert(rel, (bytes, mtime));
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn empty_folder_creates_full_tree_and_claude_link() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = default_opts("demo");
        let actions = plan(&opts, tmp.path());
        let report = apply(&actions, tmp.path());

        assert!(report.errors.is_empty());
        assert!(report.skipped.is_empty());
        assert!(report.appended.is_empty());

        let expected: &[&str] = &[
            "AGENTS.md",
            "CLAUDE.md",
            "brain/README.md",
            "brain/decisions.md",
            "brain/facts.md",
            "brain/inbox.md",
            "brain/me.md",
            "brain/people/README.md",
            "brain/projects/demo.md",
            "brain/taste.md",
            "brain/voice.md",
            "briefs/README.md",
            "briefs/TEMPLATE.md",
            "briefs/done/.gitkeep",
            "evals/README.md",
            "evals/example-eval/cases/001-example.md",
            "evals/example-eval/grader.md",
            "evals/example-eval/results/.gitkeep",
            "skills/README.md",
            "skills/example-skill/SKILL.md",
        ];

        let actual: Vec<String> = collect_files(tmp.path()).keys().cloned().collect();
        assert_eq!(actual, expected);
        assert_eq!(report.created.len(), expected.len());
        assert_eq!(std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
    }

    #[test]
    fn second_run_is_idempotent_and_preserves_contents_and_mtimes() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = default_opts("demo");

        let first = apply(&plan(&opts, tmp.path()), tmp.path());
        assert!(!first.created.is_empty());
        let before = collect_files(tmp.path());

        let second = apply(&plan(&opts, tmp.path()), tmp.path());
        let after = collect_files(tmp.path());

        assert!(second.created.is_empty());
        assert!(second.appended.is_empty());
        assert!(second.errors.is_empty());
        assert_eq!(second.skipped.len(), before.len());
        assert_eq!(before, after, "file contents and mtimes must not change");

        let text = format_text(tmp.path(), true, &second, None);
        assert!(text.contains("Everything was already there."));
        assert!(!text.contains("git add"), "nothing new to commit");
    }

    #[test]
    fn a_second_project_page_is_only_made_when_asked_for() {
        let tmp = tempfile::tempdir().unwrap();
        let mut named = default_opts("My App!");
        named.project_given = true;
        apply(&plan(&named, tmp.path()), tmp.path());

        // Later without --project: the folder's name isn't the page's.
        let report = apply(&plan(&default_opts("folder"), tmp.path()), tmp.path());
        assert!(report.created.is_empty(), "{:?}", report.created);
        assert!(!tmp.path().join("brain/projects/folder.md").exists());

        // Asked for by name, it's made.
        let mut second = default_opts("Second");
        second.project_given = true;
        let report = apply(&plan(&second, tmp.path()), tmp.path());
        assert_eq!(report.created, ["brain/projects/second.md"]);

        // A README.md or a file that isn't a page doesn't count as one.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("brain/projects")).unwrap();
        std::fs::write(tmp.path().join("brain/projects/README.md"), "# Projects\n").unwrap();
        std::fs::write(tmp.path().join("brain/projects/notes.txt"), "").unwrap();
        apply(&plan(&default_opts("folder"), tmp.path()), tmp.path());
        assert!(tmp.path().join("brain/projects/folder.md").is_file());
    }

    #[test]
    fn a_file_made_after_the_plan_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let actions = plan(&default_opts("demo"), tmp.path());
        std::fs::write(tmp.path().join("AGENTS.md"), "mine\n").unwrap();
        let report = apply(&actions, tmp.path());
        assert!(report.errors.is_empty());
        assert_eq!(report.skipped, ["AGENTS.md"]);
        assert_eq!(std::fs::read_to_string(tmp.path().join("AGENTS.md")).unwrap(), "mine\n");
    }

    #[test]
    fn a_claude_md_that_is_not_plain_text_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("CLAUDE.md"), [0xff, 0xfe, b'h', 0]).unwrap();
        let report = apply(&plan(&default_opts("demo"), tmp.path()), tmp.path());
        assert!(report.errors.is_empty());
        assert_eq!(report.skipped, ["CLAUDE.md"]);
        assert_eq!(std::fs::read(tmp.path().join("CLAUDE.md")).unwrap(), [0xff, 0xfe, b'h', 0]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_claude_md_is_not_written_through() {
        let shared = tempfile::tempdir().unwrap();
        let rules = shared.path().join("rules.md");
        std::fs::write(&rules, "# Shared rules\n").unwrap();
        // A dangling link too: creating a file there would write where it points.
        let dangling = shared.path().join("missing.md");
        for target in [&rules, &dangling] {
            let tmp = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(target, tmp.path().join("CLAUDE.md")).unwrap();
            let report = apply(&plan(&default_opts("demo"), tmp.path()), tmp.path());
            assert!(report.errors.is_empty());
            assert_eq!(report.skipped, ["CLAUDE.md"]);
        }
        assert_eq!(std::fs::read_to_string(&rules).unwrap(), "# Shared rules\n");
        assert!(!dangling.exists());
    }

    #[test]
    fn next_steps_name_only_what_was_written() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("CLAUDE.md"), "Read AGENTS.md\n").unwrap();
        let report = apply(&plan(&default_opts("demo"), tmp.path()), tmp.path());
        let text = format_text(tmp.path(), true, &report, None);
        assert!(text.contains("  1. Fill in brain/me.md"));
        assert!(text.contains("  3. Commit the new files: git add AGENTS.md brain skills evals briefs\n"));
        // Nowhere to commit to.
        assert!(!format_text(tmp.path(), false, &report, None).contains("git add"));
    }

    #[test]
    fn existing_agents_md_is_untouched_while_rest_is_created() {
        let tmp = tempfile::tempdir().unwrap();
        let custom = "# Custom rules\nDo not overwrite me.\n";
        std::fs::write(tmp.path().join("AGENTS.md"), custom).unwrap();

        let opts = default_opts("demo");
        let report = apply(&plan(&opts, tmp.path()), tmp.path());

        assert!(report.errors.is_empty());
        assert_eq!(report.skipped, ["AGENTS.md"]);
        assert!(report.created.contains(&"CLAUDE.md".to_string()));
        assert!(report.created.contains(&"brain/me.md".to_string()));
        assert_eq!(std::fs::read_to_string(tmp.path().join("AGENTS.md")).unwrap(), custom);
    }

    #[test]
    fn existing_claude_md_append_rules() {
        // Without an AGENTS.md reference: appends once, second run leaves it alone.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("CLAUDE.md"), "# My Claude notes\n").unwrap();
        let opts = default_opts("demo");

        let first = apply(&plan(&opts, tmp.path()), tmp.path());
        assert!(first.errors.is_empty());
        assert_eq!(first.appended, ["CLAUDE.md"]);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap(),
            "# My Claude notes\n\n@AGENTS.md\n"
        );

        let second = apply(&plan(&opts, tmp.path()), tmp.path());
        assert!(second.appended.is_empty());
        assert!(second.skipped.contains(&"CLAUDE.md".to_string()));
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap(),
            "# My Claude notes\n\n@AGENTS.md\n"
        );

        // Already references @AGENTS.md: untouched.
        let tmp2 = tempfile::tempdir().unwrap();
        let already = "# Notes\n@AGENTS.md\n";
        std::fs::write(tmp2.path().join("CLAUDE.md"), already).unwrap();
        let r2 = apply(&plan(&opts, tmp2.path()), tmp2.path());
        assert!(r2.appended.is_empty());
        assert_eq!(r2.skipped, ["CLAUDE.md"]);
        assert_eq!(std::fs::read_to_string(tmp2.path().join("CLAUDE.md")).unwrap(), already);

        // When AGENTS.md itself already existed: do not append to CLAUDE.md.
        let tmp3 = tempfile::tempdir().unwrap();
        std::fs::write(tmp3.path().join("AGENTS.md"), "# Existing agents\n").unwrap();
        std::fs::write(tmp3.path().join("CLAUDE.md"), "# Existing claude\n").unwrap();
        let r3 = apply(&plan(&opts, tmp3.path()), tmp3.path());
        assert!(r3.appended.is_empty());
        assert_eq!(r3.skipped, ["AGENTS.md", "CLAUDE.md"]);
        assert_eq!(std::fs::read_to_string(tmp3.path().join("CLAUDE.md")).unwrap(), "# Existing claude\n");
    }

    #[test]
    fn agent_file_variants_match_spec() {
        let tmp_agents = tempfile::tempdir().unwrap();
        let mut opts_agents = default_opts("demo");
        opts_agents.agent_file = AgentFile::Agents;
        apply(&plan(&opts_agents, tmp_agents.path()), tmp_agents.path());
        assert!(tmp_agents.path().join("AGENTS.md").is_file());
        assert!(!tmp_agents.path().join("CLAUDE.md").exists());

        let tmp_claude = tempfile::tempdir().unwrap();
        let mut opts_claude = default_opts("demo");
        opts_claude.agent_file = AgentFile::Claude;
        apply(&plan(&opts_claude, tmp_claude.path()), tmp_claude.path());
        assert!(!tmp_claude.path().join("AGENTS.md").exists());
        let claude = std::fs::read_to_string(tmp_claude.path().join("CLAUDE.md")).unwrap();
        assert!(claude.contains("# demo: how to work here"));
        assert!(claude.contains("## Before you start"));
    }

    #[test]
    fn minimal_and_no_examples_subsets() {
        let tmp_min = tempfile::tempdir().unwrap();
        let mut opts_min = default_opts("demo");
        opts_min.minimal = true;
        apply(&plan(&opts_min, tmp_min.path()), tmp_min.path());
        let files_min: Vec<String> = collect_files(tmp_min.path()).keys().cloned().collect();
        assert!(files_min.iter().any(|p| p == "AGENTS.md"));
        assert!(files_min.iter().any(|p| p == "CLAUDE.md"));
        assert!(files_min.iter().any(|p| p == "brain/me.md"));
        assert!(!files_min.iter().any(|p| p.starts_with("skills/")));
        assert!(!files_min.iter().any(|p| p.starts_with("evals/")));
        assert!(!files_min.iter().any(|p| p.starts_with("briefs/")));

        let tmp_noex = tempfile::tempdir().unwrap();
        let mut opts_noex = default_opts("demo");
        opts_noex.no_examples = true;
        apply(&plan(&opts_noex, tmp_noex.path()), tmp_noex.path());
        let files_noex: Vec<String> = collect_files(tmp_noex.path()).keys().cloned().collect();
        assert!(files_noex.contains(&"skills/README.md".to_string()));
        assert!(files_noex.contains(&"evals/README.md".to_string()));
        assert!(files_noex.contains(&"briefs/README.md".to_string()));
        assert!(!files_noex.iter().any(|p| p.contains("example-skill")));
        assert!(!files_noex.iter().any(|p| p.contains("example-eval")));
        assert!(!files_noex.contains(&"briefs/TEMPLATE.md".to_string()));
        assert!(!files_noex.contains(&"briefs/done/.gitkeep".to_string()));
    }

    #[test]
    fn dry_run_writes_nothing_and_matches_real_run() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = default_opts("demo");
        let actions = plan(&opts, tmp.path());
        let dry_report = report_from_plan(&actions);
        let dry_text = format_dry_run(tmp.path(), true, &actions, None);

        assert!(collect_files(tmp.path()).is_empty(), "dry run must not write anything");
        assert!(dry_text.contains("AGENTS.md"));
        assert!(dry_text.contains("create"));

        let real_report = apply(&plan(&opts, tmp.path()), tmp.path());
        assert_eq!(dry_report.created, real_report.created);
        assert_eq!(dry_report.skipped, real_report.skipped);
        assert_eq!(dry_report.appended, real_report.appended);
    }

    #[test]
    fn placeholders_and_slug_leave_no_braces_behind() {
        assert_eq!(project_slug("My App!"), "my-app");
        assert_eq!(project_slug("  ---  "), "project");
        assert_eq!(project_slug("Side_Fleet 2.0"), "side-fleet-2-0");

        let tmp = tempfile::tempdir().unwrap();
        let mut opts = default_opts("My App!");
        opts.name = "Mark".into();
        apply(&plan(&opts, tmp.path()), tmp.path());

        let me = std::fs::read_to_string(tmp.path().join("brain/me.md")).unwrap();
        assert!(me.contains("Name: Mark"));

        let proj = std::fs::read_to_string(tmp.path().join("brain/projects/my-app.md")).unwrap();
        assert!(proj.contains("# My App!"));

        let facts = std::fs::read_to_string(tmp.path().join("brain/facts.md")).unwrap();
        assert!(facts.contains("- (2026-12-06) Set up with sidefleet init."));

        for (rel, (bytes, _)) in collect_files(tmp.path()) {
            let text = String::from_utf8(bytes).unwrap();
            assert!(!text.contains("{{"), "unreplaced placeholder in {rel}");
        }
    }

    #[test]
    fn file_where_brain_folder_should_be_reports_error_and_creates_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("brain"), "not a directory").unwrap();

        let opts = default_opts("demo");
        let actions = plan(&opts, tmp.path());
        let report = apply(&actions, tmp.path());

        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].path, "brain");
        assert_eq!(std::fs::read_to_string(tmp.path().join("brain")).unwrap(), "not a directory");
        assert!(tmp.path().join("AGENTS.md").is_file());
        assert!(tmp.path().join("CLAUDE.md").is_file());
        assert!(tmp.path().join("skills/README.md").is_file());
        assert!(tmp.path().join("evals/README.md").is_file());
        assert!(tmp.path().join("briefs/README.md").is_file());
    }

    #[tokio::test]
    async fn worker_coverage_inside_outside_and_too_deep() {
        let _lock = ENV_LOCK.lock().await;
        let cfg_dir = tempfile::tempdir().unwrap();
        let repos_root = tempfile::tempdir().unwrap();
        let outside_root = tempfile::tempdir().unwrap();

        let inside_1 = repos_root.path().join("my-app");
        let inside_3 = repos_root.path().join("a/b/my-app");
        let too_deep = repos_root.path().join("a/b/c/my-app");
        let outside = outside_root.path().join("my-app");
        for d in [&inside_1, &inside_3, &too_deep, &outside] {
            std::fs::create_dir_all(d.join(".git")).unwrap();
        }

        let cfg_str = cfg_dir.path().to_string_lossy().to_string();
        let _guard = EnvGuard::set(&[
            ("SIDEFLEET_CONFIG_DIR", Some(&cfg_str)),
            ("SIDEFLEET_API_TOKEN", None),
        ]);

        // No worker.env yet.
        let r_unconn = fleet_report(&inside_1).await;
        assert_eq!(r_unconn.worker, WorkerCoverage::NotConnected);
        let lines_unconn = format_fleet_lines(&r_unconn).join("\n");
        assert!(lines_unconn.contains("isn't connected to Sidefleet"));
        assert!(lines_unconn.contains("sidefleet up"));

        // Write worker.env pointing at repos_root.
        std::fs::write(
            cfg_dir.path().join("worker.env"),
            format!("SIDEFLEET_REPOS={}\nSIDEFLEET_TOKEN=secret_token_never_printed\n", repos_root.path().display()),
        )
        .unwrap();

        let r_in1 = fleet_report(&inside_1).await;
        assert!(matches!(r_in1.worker, WorkerCoverage::Included { depth: 1, .. }));
        let text_in1 = format_fleet_lines(&r_in1).join("\n");
        assert!(text_in1.contains("which includes this repo"));
        assert!(!text_in1.contains("secret_token_never_printed"));

        let r_in3 = fleet_report(&inside_3).await;
        assert!(matches!(r_in3.worker, WorkerCoverage::Included { depth: 3, .. }));

        let r_deep = fleet_report(&too_deep).await;
        assert!(matches!(r_deep.worker, WorkerCoverage::TooDeep { depth: 4, .. }));
        let text_deep = format_fleet_lines(&r_deep).join("\n");
        assert!(text_deep.contains("4 levels deep"));
        assert!(text_deep.contains("--repos"));

        let r_out = fleet_report(&outside).await;
        assert!(matches!(r_out.worker, WorkerCoverage::Outside { .. }));
        let text_out = format_fleet_lines(&r_out).join("\n");
        assert!(text_out.contains("does not include this repo"));
        assert!(text_out.contains("--repos"));

        // A folder inside a checkout goes by the checkout's place.
        let folder = inside_3.join("docs/deep");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(matches!(fleet_report(&folder).await.worker, WorkerCoverage::Included { depth: 3, .. }));

        // Not a checkout at all.
        let plain = repos_root.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(fleet_report(&plain).await.worker, WorkerCoverage::NoCheckout);
    }

    #[test]
    fn places_the_scan_does_not_enter_are_not_covered() {
        let repos = tempfile::tempdir().unwrap();
        let vars = HashMap::from([("SIDEFLEET_REPOS".to_string(), repos.path().display().to_string())]);
        // The outer checkout is found; what's inside it, hidden or in a build folder isn't.
        for (rel, seen) in [("app", true), ("app/nested", false), (".hidden/app", false), ("node_modules/app", false)] {
            let dir = repos.path().join(rel);
            std::fs::create_dir_all(dir.join(".git")).unwrap();
            let coverage = check_worker_coverage(&vars, &dir);
            assert_eq!(matches!(coverage, WorkerCoverage::Included { .. }), seen, "{rel}: {coverage:?}");
            // The worker's own scan agrees.
            let found = sidefleet_worker::detect::scan_repos(repos.path(), DEFAULT_SCAN_DEPTH);
            assert_eq!(found.iter().any(|r| Path::new(&r.path) == dir), seen, "{rel}");
        }
    }

    #[tokio::test]
    async fn a_failed_fleet_check_shows_no_secrets() {
        // Nothing listens on port 9 here, and the last one isn't a URL.
        for url in ["http://me:hunter2@127.0.0.1:9", "hunter2 not a url"] {
            let RemoteCheck::Error(reason) = check_remote_fleet(url, "sfa_verysecret", "github.com/a/b").await else {
                panic!("{url} should fail");
            };
            assert!(!reason.contains("hunter2") && !reason.contains("sfa_"), "{reason}");
        }
    }

    #[test]
    fn json_output_parses_and_matches_text_paths() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("CLAUDE.md"), "# Existing\n").unwrap();
        std::fs::create_dir_all(tmp.path().join("brain")).unwrap();
        std::fs::write(tmp.path().join("brain/README.md"), "# Keep me\n").unwrap();

        let opts = default_opts("demo");
        let report = apply(&plan(&opts, tmp.path()), tmp.path());
        assert!(!report.created.is_empty());
        assert_eq!(report.skipped, ["brain/README.md"]);
        assert_eq!(report.appended, ["CLAUDE.md"]);

        let fleet = FleetReport {
            has_origin: true,
            repo_identity: Some("github.com/mark/demo".into()),
            worker: WorkerCoverage::NotConnected,
            remote: RemoteCheck::Skipped,
        };

        let text = format_text(tmp.path(), true, &report, Some(&fleet));
        let json_str = serde_json::to_string_pretty(&format_json(tmp.path(), false, true, &report, Some(&fleet))).unwrap();
        let parsed: Value = serde_json::from_str(&json_str).unwrap();

        assert_eq!(parsed["root"].as_str(), Some(tmp.path().to_string_lossy().as_ref()));
        assert_eq!(parsed["fleet"]["repo_identity"].as_str(), Some("github.com/mark/demo"));

        let created: Vec<&str> = parsed["created"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        let skipped: Vec<&str> = parsed["skipped"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        let appended: Vec<&str> = parsed["appended"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();

        assert_eq!(report.created, created);
        assert_eq!(report.skipped, skipped);
        assert_eq!(report.appended, appended);

        for p in created.iter().chain(skipped.iter()).chain(appended.iter()) {
            assert!(text.contains(p), "text output missing path {p}");
        }
    }

    #[tokio::test]
    async fn run_returns_false_on_wrong_kind_and_err_on_missing_path() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("brain"), "not a directory").unwrap();

        let ok = run(InitCli {
            path: Some(tmp.path().to_path_buf()),
            yes: true,
            name: None,
            project: Some("demo".into()),
            agent_file: None,
            minimal: false,
            no_examples: false,
            dry_run: false,
            no_fleet_check: true,
            json: true,
        })
        .await
        .unwrap();
        assert!(!ok, "wrong-kind path must return false so main exits 1");
        assert!(tmp.path().join("AGENTS.md").is_file());

        let missing = tmp.path().join("does-not-exist");
        let err = run(InitCli {
            path: Some(missing),
            yes: true,
            name: None,
            project: None,
            agent_file: None,
            minimal: false,
            no_examples: false,
            dry_run: false,
            no_fleet_check: true,
            json: false,
        })
        .await
        .unwrap_err();
        assert!(err.to_string().contains("does not exist"));
    }

    #[test]
    fn directory_where_file_is_needed_is_reported_and_rest_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("AGENTS.md")).unwrap();

        let opts = default_opts("demo");
        let report = apply(&plan(&opts, tmp.path()), tmp.path());

        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].path, "AGENTS.md");
        assert!(tmp.path().join("CLAUDE.md").is_file());
        assert!(tmp.path().join("brain/me.md").is_file());
    }

    #[test]
    fn parses_online_machines_matching_repo_identity() {
        let payload = json!([
            {
                "id": "w1",
                "display_name": "Mac mini",
                "online": true,
                "capabilities": {
                    "repos": [{"id": "github.com/mark/my-app", "name": "my-app"}],
                    "agents": {"claude": {"version": "2.1"}, "codex": {"version": "0.42"}}
                }
            },
            {
                "id": "w2",
                "display_name": "Offline box",
                "online": false,
                "capabilities": {
                    "repos": [{"id": "github.com/mark/my-app", "name": "my-app"}],
                    "agents": {"claude": {"version": "2.1"}}
                }
            },
            {
                "id": "w3",
                "display_name": "Other repo box",
                "online": true,
                "capabilities": {
                    "repos": [{"id": "github.com/mark/other", "name": "other"}],
                    "agents": {"opencode": {"version": "1.19"}}
                }
            }
        ]);

        let got = parse_online_machines(&payload, "github.com/mark/my-app").unwrap();
        assert_eq!(
            got,
            [OnlineMachine {
                name: "Mac mini".into(),
                agents: vec!["Claude Code".into(), "Codex".into()],
            }]
        );
    }
}
