use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::agent::Agent;

/// Lifecycle of a run. Transitions: queued -> running -> succeeded|failed|stopped,
/// and queued -> stopped when stopped before any worker claimed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Stopped,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::Succeeded => "succeeded",
            RunStatus::Failed => "failed",
            RunStatus::Stopped => "stopped",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => RunStatus::Queued,
            "running" => RunStatus::Running,
            "succeeded" => RunStatus::Succeeded,
            "failed" => RunStatus::Failed,
            "stopped" => RunStatus::Stopped,
            _ => return None,
        })
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            RunStatus::Succeeded | RunStatus::Failed | RunStatus::Stopped
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub id: Uuid,
    pub task: String,
    /// On a root run: a short topic for the thread, written by its agent when the task
    /// starts. None until then, and for short messages (see [`Run::topic`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Which coding agent runs the task. A follow-up keeps the thread's latest agent unless it switches.
    #[serde(default = "default_agent")]
    pub agent: Agent,
    /// Model id for that agent; empty means the machine's default (Codex, opencode, Antigravity).
    pub model: String,
    /// Reasoning effort (see [`Agent::check_effort`]); None means the agent's default.
    #[serde(default)]
    pub effort: Option<String>,
    pub repo: String,
    pub status: RunStatus,
    pub worker_id: Option<String>,
    pub stop_requested: bool,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub result: Option<Value>,
    /// Root run of the thread this run continues (None for a root).
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    /// Session id reported by the agent for this run.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Session to resume (`claude --resume`, `codex exec resume`, `opencode run --session`, `agy --conversation`), set on follow-ups.
    #[serde(default)]
    pub resume_session_id: Option<String>,
    /// Only this worker may claim the run (follow-ups must run where the session lives).
    #[serde(default)]
    pub pinned_worker_id: Option<String>,
    /// Permission mode (Claude Code's names; mapped for other agents); None means the worker's default.
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// `worktree` (own checkout and branch, default) or `checkout` (in place, one at a time per repo).
    #[serde(default = "default_isolation")]
    pub isolation: String,
    /// Move to another machine if this one drops: the worker pushes checkpoints of
    /// the worktree branch to `origin`, and a lost run is queued again elsewhere.
    #[serde(default)]
    pub failover: bool,
    /// Set on a run queued to replace one whose machine dropped: that lost run.
    #[serde(default)]
    pub moved_from: Option<Uuid>,
    /// Create the worktree from this branch on `origin` (fetched first) instead of HEAD.
    #[serde(default)]
    pub resume_from_branch: Option<String>,
    /// Images the user attached to this message (`GET /v1/images/:id`, `/v1/worker/images/:id`).
    #[serde(default)]
    pub images: Vec<ImageRef>,
    /// Other files the user attached: markdown, text, code, PDFs (`GET /v1/files/:id`, `/v1/worker/files/:id`).
    #[serde(default)]
    pub files: Vec<FileRef>,
    /// `agent` (the coding agent works on the task), `restore` (the worker puts
    /// the thread's worktree back to the snapshot in `restore_to`), `pr` (the
    /// worker commits and pushes the thread's branch and opens a pull request) or
    /// `integrate` (the worker merges the thread's branch into its room's branch,
    /// named in `context`, and pushes that) or `handoff` (the worker pushes the
    /// snapshot in `fork_commit` for the fork whose id is in `context`, which runs
    /// on another machine; see [`handoff_branch`]).
    #[serde(default = "default_kind")]
    pub kind: String,
    /// For a restore run: the snapshot commit to restore.
    #[serde(default)]
    pub restore_to: Option<String>,
    /// For a fork (a new thread continuing from another thread's message): that message's run.
    #[serde(default)]
    pub forked_from: Option<Uuid>,
    /// For a fork: the snapshot its worktree starts from (the files after that message).
    /// For a `handoff` run: the snapshot to push.
    #[serde(default)]
    pub fork_commit: Option<String>,
    /// For a fork: the earlier conversation, given to the agent ahead of the task.
    /// For a `pr` run: the pull request's title, then a blank line and its body.
    /// For an `integrate` run: the room branch to merge into.
    /// For a `handoff` run: the id of the fork it pushes the files for.
    /// For a room's task: the room brief or update, ahead of the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// On a root run: when its thread was archived (hidden from the list).
    #[serde(default)]
    pub archived_at: Option<DateTime<Utc>>,
    /// On a root run: the thread is snoozed (hidden from the list and the inbox) until then.
    /// Something new in the thread (a reply, or it starting to wait on you) ends it early.
    #[serde(default)]
    pub snoozed_until: Option<DateTime<Utc>>,
    /// On a root run: when its thread was pinned (kept at the top of the list).
    #[serde(default)]
    pub pinned_at: Option<DateTime<Utc>>,
    /// On a root run: the pull request opened from its branch, as last checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PullRequest>,
    /// The user who started this run (a task, a reply, a fork…): only machines they own run it.
    /// None for the developer key, whose runs go to machines connected with a static token.
    #[serde(default)]
    pub created_by: Option<Uuid>,
    /// The room this thread works on (set on every run of the thread).
    #[serde(default)]
    pub room_id: Option<Uuid>,
    /// A task scheduled to start later: no machine claims it before this time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_at: Option<DateTime<Utc>>,
    /// Set on a claimed run only: the org's enforcement mode (`off`, `watch`, `balanced`,
    /// `strict`), which decides whether the worker checks its tool calls. A control plane
    /// that doesn't send it predates the control plane: `off`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcement: Option<String>,
    /// For a review run: the work run it reviews.
    #[serde(default)]
    pub review_of: Option<Uuid>,
    /// On a root run: the thread's cross-model review setting (null = off,
    /// `{"agent": null}` = auto, or `{"agent": "codex", "model": "", "effort": null}`).
    /// Skipped when None so `RunSummary` (which flattens `Run`) emits a single `review` key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Value>,
    /// On a finished review run: the parsed verdict `{verdict, summary, reasons, checks}`.
    #[serde(default)]
    pub verdict: Option<Value>,
    /// Budget envelope this run draws from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_id: Option<Uuid>,
    /// Per-run hard spending cap in USD microdollars (1_000_000 = $1.00).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_cap_micros: Option<i64>,
}

/// The event a machine posts when a thread's topic is written: `{"title": "..."}`.
pub const TITLE_EVENT: &str = "title";
/// The longest topic kept.
pub const MAX_TITLE_CHARS: usize = 80;

impl Run {
    /// What to call this run's thread: its topic, else the first line of its message.
    pub fn topic(&self) -> &str {
        self.title.as_deref().unwrap_or_else(|| first_line(&self.task))
    }
}

/// The first line of `s` with something on it, trimmed.
pub fn first_line(s: &str) -> &str {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

/// A topic as kept: one line, no quotes around it or full stop after it, cut to
/// [`MAX_TITLE_CHARS`]. None when nothing is left.
pub fn clean_title(s: &str) -> Option<String> {
    let line = first_line(s).split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.trim_matches(['"', '\'', '“', '”', '`']).trim_end_matches('.').trim();
    if line.is_empty() {
        return None;
    }
    Some(match line.char_indices().nth(MAX_TITLE_CHARS) {
        Some((i, _)) => format!("{}…", line[..i].trim_end()),
        None => line.to_string(),
    })
}

/// A GitHub pull request for a thread's branch. Everything after `state` is what the
/// machine saw when it last looked; older machines report only the first three.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PullRequest {
    pub url: String,
    pub number: i64,
    /// `open`, `merged` or `closed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The branch it merges into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// `approved`, `changes_requested` or `review_required`; none when the repo asks for no review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// GitHub says it can't merge cleanly into `base`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conflicts: bool,
    /// The checks on its last commit; none when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<PrChecks>,
}

/// A pull request's checks, counted, with the ones that failed by name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrChecks {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
    /// The first few that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailedCheck>,
}

/// A check that failed on a pull request, and where to read why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailedCheck {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl PullRequest {
    /// What the control plane keeps of a machine's report: links that aren't `https`
    /// are dropped and text is cut short, since the page shows all of it.
    pub fn cleaned(mut self) -> Self {
        fn cut(s: &mut String, n: usize) {
            if let Some((i, _)) = s.char_indices().nth(n) {
                s.truncate(i);
            }
        }
        for s in [&mut self.title, &mut self.base].into_iter().flatten() {
            cut(s, 300);
        }
        if !matches!(self.review.as_deref(), None | Some("approved" | "changes_requested" | "review_required")) {
            self.review = None;
        }
        if let Some(c) = &mut self.checks {
            c.failing.truncate(5);
            for f in &mut c.failing {
                cut(&mut f.name, 200);
                if !f.url.as_deref().is_some_and(|u| u.starts_with("https://")) {
                    f.url = None;
                }
            }
        }
        self
    }
}

/// A thread whose open pull request a worker should look at again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrCheck {
    pub thread: Uuid,
    pub url: String,
}

/// `POST /v1/worker/prs`: what a worker found out about threads' pull requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrReports {
    pub worker_id: String,
    pub prs: Vec<PrReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrReport {
    pub thread: Uuid,
    pub pr: PullRequest,
}

/// What a `pr` run is asked to do. Machines that can manage pull requests get it
/// as JSON in the run's `context`; older ones get the legacy `title\n\nbody` text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrRequest {
    /// The title and description to use; none to write them (or fall back).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Have the thread's agent write the title and description when opening one.
    #[serde(default)]
    pub write: bool,
    /// Open it as a draft.
    #[serde(default)]
    pub draft: bool,
    /// Changed files to leave out of the commit; they stay in the worktree.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// From the task, for when nothing better is given or written.
    #[serde(default)]
    pub fallback_title: String,
    #[serde(default)]
    pub fallback_body: String,
    /// The thread's messages, oldest first, for whoever writes the description.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<String>,
}

impl PrRequest {
    /// A `pr` run's context, in either form.
    pub fn parse(context: &str) -> Self {
        if context.trim_start().starts_with('{') {
            if let Ok(r) = serde_json::from_str(context) {
                return r;
            }
        }
        let (title, body) = context.split_once("\n\n").unwrap_or((context, ""));
        PrRequest { fallback_title: title.trim().to_string(), fallback_body: body.to_string(), ..Default::default() }
    }

    /// The legacy context older machines read: the title, a blank line, the body.
    pub fn legacy_context(&self) -> String {
        format!("{}\n\n{}", self.title.as_deref().unwrap_or(&self.fallback_title), self.body.as_deref().unwrap_or(&self.fallback_body))
    }
}

/// A pull request someone authored, as their machine saw it on GitHub (the Pull requests page).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AuthoredPr {
    pub url: String,
    pub number: i64,
    /// `owner/name`.
    pub repo: String,
    pub title: String,
    /// `open`, `merged` or `closed`.
    pub state: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub additions: i64,
    #[serde(default)]
    pub deletions: i64,
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<PrChecks>,
}

/// `POST /v1/worker/pull-requests`: what a machine found when asked to list pull requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthoredPrsReport {
    pub worker_id: String,
    pub prs: Vec<AuthoredPr>,
    /// Why it couldn't look (no `gh`, signed out), when it couldn't at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// How a `merge` run merges the thread's pull request: its `context`, as JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeRequest {
    /// `squash`, `merge` or `rebase`.
    pub method: String,
    pub url: String,
}

pub fn default_kind() -> String {
    "agent".into()
}

/// A stored image, as runs and events refer to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageRef {
    pub id: Uuid,
    pub media_type: String,
    pub bytes: usize,
}

/// An image sent with a task or reply: base64 `data` of a PNG, JPEG, GIF or WebP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageUpload {
    pub media_type: String,
    pub data: String,
}

/// Images one message may carry.
pub const MAX_ATTACHED_IMAGES: usize = 8;

/// A stored file the user attached, as runs refer to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRef {
    pub id: Uuid,
    /// The file's own name (no folders), as the agent sees it.
    pub name: String,
    pub media_type: String,
    pub bytes: usize,
}

/// A file sent with a task or reply: its `name` and base64 `data`. Any type;
/// the agent is told where it is and reads it (or `--file` for opencode).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileUpload {
    pub name: String,
    #[serde(default)]
    pub media_type: String,
    pub data: String,
}

/// Files (other than images) one message may carry.
pub const MAX_ATTACHED_FILES: usize = 8;

pub fn default_agent() -> Agent {
    Agent::Claude
}

pub fn default_isolation() -> String {
    "worktree".into()
}

pub const ISOLATION_MODES: &[&str] = &["worktree", "checkout"];

/// A root run plus what the page needs to list a thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunSummary {
    #[serde(flatten)]
    pub run: Run,
    /// Number of follow-up messages in the thread.
    pub follow_ups: i64,
    /// Status of the most recent run in the thread.
    pub thread_status: RunStatus,
    /// Last activity in the thread.
    pub last_activity_at: DateTime<Utc>,
    /// Tool calls in the thread waiting for someone to approve or deny them ("Ask me").
    #[serde(default)]
    pub pending_approvals: i64,
    /// The agent of the thread's running message, else its latest; a follow-up can switch it.
    #[serde(default = "default_agent")]
    pub latest_agent: Agent,
    /// That message's model; empty means the machine's default.
    #[serde(default)]
    pub latest_model: String,
    /// That message's reasoning effort; None means the agent's default.
    #[serde(default)]
    pub latest_effort: Option<String>,
    /// The last machine to take a message of the thread; a moved thread has changed machines.
    #[serde(default)]
    pub latest_worker_id: Option<String>,
    /// Why a queued thread no machine takes now: the agent is suspended on every machine that
    /// could run it (`{reason: "agent_suspended", agent_id, agent, machine, worker_id, by, why,
    /// at}`), or every one of them has all its task slots taken (`{reason: "busy", machine,
    /// worker_id, busy, slots, machines, holders: [{task_id, title, waiting_on_you}]}`). The
    /// first such machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Value>,
    /// The thread's review state for the list: `{setting, state, agent, verdict}`,
    /// or null when there's no review and the thread's review setting is off.
    #[serde(default)]
    pub review: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEvent {
    pub run_id: Uuid,
    pub seq: i64,
    pub kind: String,
    pub payload: Value,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Worker {
    pub id: String,
    pub display_name: String,
    pub capabilities: Capabilities,
    pub last_heartbeat_at: DateTime<Utc>,
}

/// What a worker machine can do. Reported on register and on every heartbeat.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Capabilities {
    #[serde(default)]
    pub agents: Agents,
    #[serde(default)]
    pub repos: Vec<RepoInfo>,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub os: String,
    /// Build of the worker binary, e.g. `0.1.0 (2026-10-20 8ec33ec)`.
    #[serde(default)]
    pub version: String,
    /// Live machine numbers, refreshed on every heartbeat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemStats>,
    /// Task slots: how many may run at once and how many are busy right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Slots>,
    /// This worker's build answers "Clean up" on the Machines page.
    #[serde(default)]
    pub can_clean_worktrees: bool,
    /// This worker's build runs `handoff` runs: it pushes a thread's files for a
    /// fork that runs on another machine.
    #[serde(default)]
    pub can_hand_off_files: bool,
    /// This worker's build reads a `pr` run's options (files to leave out, a title
    /// the agent writes, drafts), runs `merge` runs and lists the pull requests its
    /// GitHub user authored for the Pull requests page.
    #[serde(default)]
    pub can_manage_prs: bool,
    /// Where this worker creates and clones new projects (its repos folder). Set only
    /// by builds that take [`NewRepoJob`]s; the page offers "New project" on those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_repos_root: Option<String>,
    /// Agents installed here whose sign-in has expired: the machine takes no tasks for them
    /// until a recheck (or a sign-in from the page) finds them signed in again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signed_out: Vec<SignedOut>,
    /// This worker's build signs agents in when the page asks (see [`SignInJob`]).
    #[serde(default)]
    pub can_sign_in: bool,
    /// This worker's build writes a thread's title again when the page asks (see [`TitleJob`]).
    #[serde(default)]
    pub can_write_titles: bool,
    /// OpenRouter budgeted benchmark capability advertised by workers with local budget policy enabled.
    /// Kept separate from `agents.opencode.models` so budget models never leak into normal composers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrouter_budget: Option<OpenRouterBudgetCapability>,
}

impl Capabilities {
    /// The agents this machine can take tasks for now: installed and not signed out.
    pub fn claimable(&self) -> Vec<Agent> {
        self.agents.runnable().into_iter().filter(|a| !self.is_signed_out(*a)).collect()
    }

    pub fn is_signed_out(&self, agent: Agent) -> bool {
        self.signed_out.iter().any(|s| s.agent == agent)
    }
}

/// An agent on a machine whose sign-in expired.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedOut {
    pub agent: Agent,
    pub since: DateTime<Utc>,
    /// The agent's own words, one line, redacted.
    #[serde(default)]
    pub message: String,
}

/// The page asks a machine to sign one of its agents in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignInJob {
    pub id: Uuid,
    pub agent: Agent,
}

/// The page asks a thread's machine to have its agent write the thread's title again,
/// from the messages people sent in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleJob {
    pub id: Uuid,
    pub agent: Agent,
    /// The thread's messages, first to latest (long ones cut).
    pub messages: Vec<String>,
    /// The title it has now, which the new one shouldn't repeat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
}

/// What came of a [`TitleJob`]: the new title, or why there is none.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TitleDone {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// How a sign-in on a machine is going, as the worker reports it. `link` and `user_code`
/// are sensitive: the control plane relays them to the person who asked and keeps nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SignInUpdate {
    /// `link` (the CLI printed its sign-in link), `needs_code` (it asks for the code the
    /// sign-in page shows), `working`, `done` or `failed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// A code to type on the sign-in page (device sign-in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// What the worker reads back during a sign-in: a code the person pasted (handed over
/// once), or that they gave up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SignInControl {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default)]
    pub cancelled: bool,
}

/// A new project to make on a machine: an empty git repo, or a clone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewRepoSource {
    /// `git init`, a README and a first commit.
    Init,
    /// `git clone <url>`.
    Clone { url: String },
}

/// What the control plane hands a worker to create, by claim or heartbeat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewRepoJob {
    pub id: Uuid,
    /// The folder's name under the repos root.
    pub name: String,
    #[serde(flatten)]
    pub source: NewRepoSource,
}

/// What the worker reports for a [`NewRepoJob`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewRepoDone {
    pub worker_id: String,
    /// The repo as a scan reports it; None when it failed.
    #[serde(default)]
    pub repo: Option<RepoInfo>,
    #[serde(default)]
    pub error: Option<String>,
    /// It was made, but something short of it went wrong.
    #[serde(default)]
    pub warning: Option<String>,
}

/// A folder name a new project may take: letters, digits, `-`, `_` and `.`, not
/// starting with a dot, at most 100 characters.
pub fn valid_repo_folder(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The folder a clone of `url` goes in: its last path part, without `.git`.
pub fn clone_folder(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    let last = u.rsplit(['/', ':']).next().unwrap_or("");
    last.strip_suffix(".git").unwrap_or(last).to_string()
}

/// What the Machines page asks of a machine's worktrees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum WorktreeCleanupRequest {
    /// List what a cleanup would do, deleting nothing.
    Preview,
    /// Remove these threads' worktrees (root run ids), if they are still safe to.
    Remove { ids: Vec<Uuid> },
}

/// Why a worktree would go or stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeState {
    Merged,
    OnDefault,
    InUse,
    Changes,
    Unmerged,
    OtherBranch,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorktreeItem {
    pub root_id: Uuid,
    pub repo: String,
    pub branch: String,
    pub state: WorktreeState,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorktreePreview {
    pub items: Vec<WorktreeItem>,
}

/// What a worker reports back for a [`WorktreeCleanupRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeCleanupResult {
    Preview(WorktreePreview),
    Removed(WorktreeCleanup),
}

/// What a worktree cleanup did on a machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorktreeCleanup {
    pub removed: usize,
    pub freed_bytes: u64,
    /// A task is running in it, or it is locked.
    pub kept_in_use: usize,
    /// Uncommitted or untracked files.
    pub kept_changes: usize,
    /// Commits that aren't merged, or another branch checked out.
    pub kept_unmerged: usize,
    pub failed: usize,
    /// The worktrees removed.
    #[serde(default)]
    pub items: Vec<WorktreeItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SystemStats {
    pub cpu_cores: usize,
    /// Average CPU busy percentage across cores since the previous sample.
    pub cpu_percent: f32,
    pub load_avg_1m: f64,
    pub mem_total_mb: u64,
    pub mem_used_mb: u64,
    /// Disk holding the repos folder.
    pub disk_total_gb: f64,
    pub disk_free_gb: f64,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Slots {
    pub parallel: usize,
    pub active: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Agents {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude: Option<ClaudeAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex: Option<CodexAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode: Option<OpencodeAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antigravity: Option<AntigravityAgent>,
    /// A local model server, not an agent: opencode can use its models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ollama: Option<OllamaAgent>,
}

impl Agents {
    /// The agents this machine can run tasks with.
    pub fn runnable(&self) -> Vec<Agent> {
        let mut v = Vec::new();
        if self.claude.is_some() {
            v.push(Agent::Claude);
        }
        if self.codex.is_some() {
            v.push(Agent::Codex);
        }
        if self.opencode.is_some() {
            v.push(Agent::Opencode);
        }
        if self.antigravity.is_some() {
            v.push(Agent::Antigravity);
        }
        v
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClaudeAgent {
    pub version: String,
    /// Whether a trivial `claude -p` succeeded, i.e. the CLI is signed in.
    pub signed_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_error: Option<String>,
    /// What each alias runs here, `fable` to `claude-fable-5-2`. Empty from
    /// older workers, and when Claude Code wouldn't say.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
    /// The slash commands and skills Claude Code offers outside any project:
    /// built in, the user's own and the plugins'. Empty from older workers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<SlashCommand>,
}

/// A slash command or skill the composer can offer after `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    /// Without the slash: `review`, `stripe:test-cards`.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What it takes after its name, e.g. `[pr number]`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub argument_hint: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CodexAgent {
    pub version: String,
    /// From `codex login status`; None when not checked (older workers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
    /// Models this machine's Codex offers (`codex debug models`, the listed ones).
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpencodeAgent {
    pub version: String,
    /// `provider/model` ids opencode can use here (`opencode models`), e.g.
    /// `openrouter/moonshotai/kimi-k2`; capped, see the worker's detection.
    #[serde(default)]
    pub models: Vec<String>,
    /// Number of models before the cap.
    #[serde(default)]
    pub models_total: usize,
}

/// Google's Antigravity CLI (`agy`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AntigravityAgent {
    pub version: String,
    /// Whether `agy models` worked, i.e. the CLI is signed in; None when it couldn't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
    /// Model ids the machine's Google sign-in offers (`agy models`), each with its
    /// reasoning effort: `gemini-4-neon-high`.
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OllamaAgent {
    pub version: String,
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoInfo {
    /// Path relative to the worker's repos root, e.g. `golf/pgs-web`.
    pub name: String,
    /// Absolute path on the worker machine.
    pub path: String,
    /// The project's identity across machines: the normalised `origin` remote
    /// (`github.com/foodaka/side-fleet`), or `name` when there is no remote.
    /// Empty from older workers; treat as `name`.
    #[serde(default)]
    pub id: String,
    /// The project's own skills and slash commands (`.claude/skills`, `.claude/commands`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<SlashCommand>,
    /// When the checkout last had a commit (from its reflog); None when unknown or from
    /// older workers. The first-task screen picks recently worked-on repos with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_at: Option<DateTime<Utc>>,
}

impl RepoInfo {
    /// Identity used to match tasks to machines (falls back to the path name).
    pub fn key(&self) -> &str {
        if self.id.is_empty() { &self.name } else { &self.id }
    }
}

/// Normalise a git remote URL into a host/path identity, so the same project
/// matches on every machine whatever its folder is called. Credentials, ports,
/// `.git` and trailing slashes are dropped; the result is lower-case.
///
/// `git@github.com:Foo/Bar.git`, `https://user:tok@github.com/foo/bar`,
/// `ssh://git@github.com:22/foo/bar.git` all become `github.com/foo/bar`.
pub fn repo_identity(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let (host, path) = if let Some(rest) = url.split_once("://").map(|(_, r)| r) {
        // scheme://[user[:pass]@]host[:port]/path
        let rest = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
        let (hostport, path) = rest.split_once('/')?;
        (hostport.split(':').next().unwrap_or(hostport), path)
    } else if let Some((left, path)) = url.split_once(':') {
        // scp-like: [user@]host:path (but not a Windows drive or a local path)
        if left.contains('/') || left.len() <= 1 {
            return None;
        }
        (left.rsplit_once('@').map(|(_, h)| h).unwrap_or(left), path)
    } else {
        return None; // a local path remote: no cross-machine identity
    };
    let path = path.trim_matches('/').trim_end_matches(".git").trim_matches('/');
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("{}/{}", host.to_ascii_lowercase(), path.to_ascii_lowercase()))
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn topics_are_one_short_line() {
        assert_eq!(clean_title("\n \"Fix  the login\tloop.\"\nand more").as_deref(), Some("Fix the login loop"));
        assert_eq!(clean_title(" \n\"\" "), None);
        let long = clean_title(&"é".repeat(200)).unwrap();
        assert_eq!(long.chars().count(), MAX_TITLE_CHARS + 1);
        assert!(long.ends_with('…'));
        assert_eq!(first_line("\n\n  Fix it \nnow"), "Fix it");
    }
}

#[cfg(test)]
mod new_repo_tests {
    use super::*;

    #[test]
    fn folder_names() {
        for ok in ["my-app", "app_2", "a.b", "X"] {
            assert!(valid_repo_folder(ok), "{ok}");
        }
        for bad in ["", ".hidden", "a/b", "..", "a b", "~", &"x".repeat(101)] {
            assert!(!valid_repo_folder(bad), "{bad}");
        }
    }

    #[test]
    fn clone_folders() {
        assert_eq!(clone_folder("git@github.com:acme/web-app.git"), "web-app");
        assert_eq!(clone_folder("https://github.com/acme/web-app/"), "web-app");
        assert_eq!(clone_folder("https://gitlab.com/acme/tools.git"), "tools");
    }

    #[test]
    fn job_wire_form() {
        let j = NewRepoJob { id: Uuid::nil(), name: "x".into(), source: NewRepoSource::Clone { url: "u".into() } };
        let v = serde_json::to_value(&j).unwrap();
        assert_eq!(v["kind"], "clone");
        assert_eq!(v["url"], "u");
        assert_eq!(serde_json::from_value::<NewRepoJob>(v).unwrap(), j);
    }
}

#[cfg(test)]
mod identity_tests {
    use super::repo_identity;

    #[test]
    fn normalises_common_remote_forms() {
        let want = Some("github.com/foodaka/side-fleet".to_string());
        assert_eq!(repo_identity("git@github.com:foodaka/side-fleet.git"), want);
        assert_eq!(repo_identity("git@github.com:Foodaka/Side-Fleet"), want);
        assert_eq!(repo_identity("https://github.com/foodaka/side-fleet.git"), want);
        assert_eq!(repo_identity("https://github.com/foodaka/side-fleet/"), want);
        assert_eq!(repo_identity("https://x-access-token:ghp_secret@github.com/foodaka/side-fleet.git"), want);
        assert_eq!(repo_identity("ssh://git@github.com:22/foodaka/side-fleet.git"), want);
        assert_eq!(repo_identity("https://gitlab.example.com:8443/group/sub/proj.git"), Some("gitlab.example.com/group/sub/proj".into()));
    }

    #[test]
    fn local_paths_have_no_identity() {
        assert_eq!(repo_identity("/srv/git/project.git"), None);
        assert_eq!(repo_identity("../other"), None);
        assert_eq!(repo_identity("C:/repos/x"), None);
        assert_eq!(repo_identity(""), None);
    }
}

// ---- developer API wire types ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRunRequest {
    pub task: String,
    /// claude (default), codex, opencode or antigravity.
    #[serde(default)]
    pub agent: Option<String>,
    /// A model for that agent; may be empty for codex, opencode and antigravity (the machine's default).
    #[serde(default)]
    pub model: String,
    /// Reasoning effort for that agent (see `Agent::efforts`); the agent's default when absent.
    #[serde(default)]
    pub effort: Option<String>,
    pub repo: String,
    /// acceptEdits (default), bypassPermissions, plan, ask, default, dontAsk.
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// worktree (default) or checkout.
    #[serde(default)]
    pub isolation: Option<String>,
    /// Run on this machine only; any machine with the repo when absent.
    #[serde(default)]
    pub worker_id: Option<String>,
    /// Move to another machine if this one drops (off by default). Pushes
    /// checkpoints of the task's `sidefleet/...` branch to the repo's `origin`.
    #[serde(default)]
    pub failover: bool,
    /// Images for the agent to look at, up to `MAX_ATTACHED_IMAGES`.
    #[serde(default)]
    pub images: Vec<ImageUpload>,
    /// Files for the agent to read, up to `MAX_ATTACHED_FILES`.
    #[serde(default)]
    pub files: Vec<FileUpload>,
    /// Start later: no machine picks the task up before this time (at most
    /// `MAX_START_DELAY_DAYS` ahead). Absent: as soon as a machine can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_at: Option<DateTime<Utc>>,
    /// Cross-model review setting: `"off"`, `"auto"`, or `{agent, model?, effort?}`.
    /// Absent: use the project's setting (default off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Value>,
}

/// How far ahead a task can be scheduled to start.
pub const MAX_START_DELAY_DAYS: i64 = 30;

/// Continue a thread: a new run that resumes the previous session with the same agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FollowUpRequest {
    pub task: String,
    /// Switch the thread to another agent (claude, codex, opencode or antigravity) from this message on.
    /// It starts its own session in the same worktree with a transcript of the thread so far.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// Without it: the effort this agent last used in the thread.
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub images: Vec<ImageUpload>,
    /// Files for the agent to read, up to `MAX_ATTACHED_FILES`.
    #[serde(default)]
    pub files: Vec<FileUpload>,
}

/// Fork a thread at a message into a new thread, with any agent and model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkRequest {
    /// The first message of the new thread.
    pub task: String,
    /// claude (default), codex, opencode or antigravity.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// Run on this machine. Absent: on the machine with the message's files, or any machine
    /// when there is no snapshot. Another machine starts from its own HEAD, without the files.
    #[serde(default)]
    pub worker_id: Option<String>,
}

/// Archive or unarchive a thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRequest {
    pub archived: bool,
}

/// Pin a thread to the top of the list, or unpin it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinRequest {
    pub pinned: bool,
}

/// Snooze a thread until a time, or wake it now (`until` null).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnoozeRequest {
    pub until: Option<DateTime<Utc>>,
}

/// Change a thread's automatic cross-model review setting (`PUT /v1/runs/:id/review`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetReviewRequest {
    /// `"off"`, `"auto"`, `{agent, model?, effort?}`, or `null` (off).
    pub review: Value,
}

/// Start a review now on a finished thread (`POST /v1/runs/:id/review`). All fields optional.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StartReviewRequest {
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// What the reviewer should look at hardest; at most 1000 characters.
    #[serde(default)]
    pub focus: Option<String>,
}

/// A repo's cross-model review defaults (`GET /v1/project-settings`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub repo: String,
    /// Stored review setting: null (off), `{"agent": null}` (auto), or `{agent, model, effort}`.
    #[serde(default)]
    pub review: Option<Value>,
    /// Optional work-agent -> reviewer-agent overrides; null means the default pairing.
    #[serde(default)]
    pub pairing: Option<BTreeMap<String, String>>,
    pub updated_at: DateTime<Utc>,
}

/// Update a repo's cross-model review defaults (`PUT /v1/project-settings`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetProjectSettingsRequest {
    pub repo: String,
    /// `"off"`, `"auto"`, `{agent, model?, effort?}`, or `null` (off).
    #[serde(default)]
    pub review: Value,
    /// Optional work-agent -> reviewer-agent overrides; absent or null resets to default pairing.
    #[serde(default)]
    pub pairing: Option<BTreeMap<String, String>>,
}

pub const PERMISSION_MODES: &[&str] = &["acceptEdits", "bypassPermissions", "plan", ASK_MODE, "default", "dontAsk"];

/// Sidefleet's own permission mode, "Ask me": Claude Code reads and edits files in the
/// workspace on its own and asks the person on the page before anything else (shell
/// commands, fetches, MCP tools). The worker relays each question as an [`Approval`].
pub const ASK_MODE: &str = "ask";

// ---- tool approvals ("Ask me") ----

/// How long a tool call waits for a decision before it is denied.
pub const DEFAULT_APPROVAL_TIMEOUT_SECS: u64 = 15 * 60;
/// The longest wait a worker may ask for.
pub const MAX_APPROVAL_TIMEOUT_SECS: u64 = 24 * 60 * 60;

/// Lifecycle of an approval. Only a pending one changes, and only once:
/// pending -> approved | denied | expired (nobody decided in time) | cancelled (the run ended).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    Expired,
    Cancelled,
}

/// What can happen to an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAction {
    Approve,
    Deny,
    /// Its time ran out (the worker asked after the deadline).
    Expire,
    /// Its run ended (finished, stopped, lost).
    Cancel,
}

impl ApprovalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Denied => "denied",
            ApprovalStatus::Expired => "expired",
            ApprovalStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => ApprovalStatus::Pending,
            "approved" => ApprovalStatus::Approved,
            "denied" => ApprovalStatus::Denied,
            "expired" => ApprovalStatus::Expired,
            "cancelled" => ApprovalStatus::Cancelled,
            _ => return None,
        })
    }

    /// The status after `action`, or None when it cannot happen (already decided).
    /// `overdue` means the deadline has passed: a late approve or deny expires it instead.
    pub fn after(self, action: ApprovalAction, overdue: bool) -> Option<ApprovalStatus> {
        if self != ApprovalStatus::Pending {
            return None;
        }
        Some(match action {
            ApprovalAction::Approve | ApprovalAction::Deny if overdue => ApprovalStatus::Expired,
            ApprovalAction::Approve => ApprovalStatus::Approved,
            ApprovalAction::Deny => ApprovalStatus::Denied,
            ApprovalAction::Expire => ApprovalStatus::Expired,
            ApprovalAction::Cancel => ApprovalStatus::Cancelled,
        })
    }
}

/// A tool call waiting for (or given) a decision from the person on the page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub id: Uuid,
    pub run_id: Uuid,
    /// The agent's tool, e.g. `Bash`, `WebFetch`, `mcp__github__create_issue`.
    pub tool_name: String,
    /// The tool's input, redacted and with long strings clipped.
    pub input: Value,
    /// The agent's id for the tool call (`tool_use` events carry the same `id`).
    #[serde(default)]
    pub tool_use_id: Option<String>,
    pub status: ApprovalStatus,
    /// Why it was denied, expired or cancelled, as the agent is told.
    #[serde(default)]
    pub message: Option<String>,
    /// Who decided: a GitHub login, or `developer key`.
    #[serde(default)]
    pub decided_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[serde(default)]
    pub decided_at: Option<DateTime<Utc>>,
    /// For an approval a policy asked for: what it is bound to (`policy::action_digest`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// The worker asks the page about a tool call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub tool_name: String,
    pub input: Value,
    #[serde(default)]
    pub tool_use_id: Option<String>,
    /// How long to wait for a decision (default [`DEFAULT_APPROVAL_TIMEOUT_SECS`]).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// Body of approve / deny; both fields optional.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DecideApprovalRequest {
    /// For a denial: what to tell the agent instead of the default.
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRunResponse {
    pub id: Uuid,
    pub status: RunStatus,
}

// ---- worker API wire types ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterWorkerRequest {
    pub id: String,
    pub display_name: String,
    pub capabilities: Capabilities,
    /// Runs this worker is executing right now. Any run assigned to it that is
    /// not listed here was lost (worker restart, crash) and gets failed.
    #[serde(default)]
    pub active_runs: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatRequest {
    pub id: String,
    pub capabilities: Capabilities,
    #[serde(default)]
    pub active_runs: Vec<Uuid>,
}

/// Returned on every heartbeat.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    /// The control plane's build, for the worker to compare against its own.
    #[serde(default)]
    pub server_version: String,
    /// Someone pressed Update on the Machines page: update when idle, then restart.
    #[serde(default)]
    pub update_requested: bool,
    /// Someone is cleaning up this machine's worktrees from the Machines page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_cleanup: Option<WorktreeCleanupRequest>,
    /// Open pull requests this worker opened, due to be checked for a merge or close.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_prs: Vec<PrCheck>,
    /// Runs the worker reported active that are already over here (stopped on the
    /// page while the worker was stuck): end them and free their slots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finished_runs: Vec<Uuid>,
    /// Worker routes take gzip-compressed bodies (`Content-Encoding: gzip`).
    #[serde(default)]
    pub accepts_gzip: bool,
    /// The Pull requests page is open: list the pull requests this machine's GitHub
    /// user authored and report them (`POST /v1/worker/pull-requests`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub list_pull_requests: bool,
    /// New projects to make here that no claim has taken (the machine is busy).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_repos: Vec<NewRepoJob>,
    /// Agents to sign in on this machine, asked for on the page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sign_ins: Vec<SignInJob>,
    /// Thread titles to write again here, asked for on the page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<TitleJob>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimRequest {
    pub worker_id: String,
    /// Repo names (relative paths) this worker has checked out.
    pub repos: Vec<String>,
    /// Repos where an in-place (`checkout`) run is active; runs for these are skipped.
    #[serde(default)]
    pub busy_repos: Vec<String>,
    /// Agents installed on this machine (claude, codex, opencode, antigravity). Empty from
    /// older workers, which only run Claude Code.
    #[serde(default)]
    pub agents: Vec<String>,
    /// This machine's task slots right now, so the control plane can hand a task
    /// to the least busy machine. None from older workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Slots>,
    /// Kinds of run this worker can execute (`agent`, `restore`, `fork`, `handoff`…). Empty
    /// from older workers, which only run plain `agent` runs.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Hold the request up to this many seconds until a run is claimable,
    /// instead of answering 204 at once. None from older workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEvent {
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostEventsRequest {
    pub events: Vec<NewEvent>,
}

/// The reply text an agent is writing (see [`crate::LIVE_TEXT`]), for whoever
/// follows the run right now. Never stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveTextRequest {
    pub text: String,
}

/// Returned to the worker after posting events and from the control endpoint,
/// so it learns about a stop request without an extra round trip.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunControl {
    pub status: RunStatus,
    pub stop_requested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinishRunRequest {
    pub status: RunStatus,
    #[serde(default)]
    pub result: Option<Value>,
    /// The agent stopped because this machine's account hit its usage limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit: Option<UsageLimit>,
    /// The agent failed at once because its sign-in on this machine has expired (its words,
    /// one line). The run goes back to the queue instead of failing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_out: Option<String>,
}

/// An agent run ended on the account's usage or rate limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageLimit {
    /// When the limit resets, if the agent said; the control plane assumes an hour otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<DateTime<Utc>>,
}

#[cfg(test)]
mod approval_tests {
    use super::{ApprovalAction::*, ApprovalStatus::*};

    #[test]
    fn only_a_pending_approval_changes() {
        assert_eq!(Pending.after(Approve, false), Some(Approved));
        assert_eq!(Pending.after(Deny, false), Some(Denied));
        assert_eq!(Pending.after(Expire, false), Some(Expired));
        assert_eq!(Pending.after(Cancel, false), Some(Cancelled));
        for done in [Approved, Denied, Expired, Cancelled] {
            for action in [Approve, Deny, Expire, Cancel] {
                assert_eq!(done.after(action, false), None, "{done:?} + {action:?}");
                assert_eq!(done.after(action, true), None, "{done:?} + {action:?} late");
            }
        }
    }

    #[test]
    fn a_late_decision_expires_instead() {
        assert_eq!(Pending.after(Approve, true), Some(Expired));
        assert_eq!(Pending.after(Deny, true), Some(Expired));
        assert_eq!(Pending.after(Cancel, true), Some(Cancelled));
    }

    #[test]
    fn statuses_round_trip() {
        for s in [Pending, Approved, Denied, Expired, Cancelled] {
            assert_eq!(super::ApprovalStatus::parse(s.as_str()), Some(s));
            assert_eq!(serde_json::to_value(s).unwrap(), s.as_str());
        }
    }
}

/// The branch on `origin` a `handoff` run pushes a fork's files to, for the
/// fork's machine to fetch (it deletes the branch once it has them).
pub fn handoff_branch(fork_id: Uuid) -> String {
    format!("sidefleet/handoff-{}", &fork_id.simple().to_string()[..8])
}

/// The sentence in a fork's transcript header that says its files came along.
pub const FORK_FILES_HERE: &str = "The files in your working directory already include every change made in it.";
/// What a fork's machine says instead when the files did not come along.
pub const FORK_FILES_MISSING: &str = "The files from that conversation are NOT in your working directory: it starts \
from this repository's own branch instead, so changes the transcript mentions are not here unless they were pushed \
or merged. Check before relying on them, and tell the user if work has to be redone.";

/// A fork transcript, told that the files from the conversation did not come along.
pub fn fork_context_without_files(context: &str) -> String {
    context.replacen(FORK_FILES_HERE, FORK_FILES_MISSING, 1)
}

/// Claim kind advertised by workers that can prepare and execute OpenRouter budgeted runs.
pub const BUDGET_OPENROUTER_KIND: &str = "budget_openrouter";

/// OpenRouter budget capability reported by a worker in `Capabilities`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenRouterBudgetCapability {
    pub enabled: bool,
    pub max_budget_usd: f64,
    pub max_daily_spend_usd: f64,
    #[serde(default)]
    pub models: Vec<String>,
}

/// Lifecycle status of a benchmark budget envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetStatus {
    Preparing,
    InsufficientBalance,
    AwaitingConfirmation,
    Ready,
    Completed,
    Exhausted,
    Failed,
    Cancelled,
    Expired,
}

impl BudgetStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::InsufficientBalance => "insufficient_balance",
            Self::AwaitingConfirmation => "awaiting_confirmation",
            Self::Ready => "ready",
            Self::Completed => "completed",
            Self::Exhausted => "exhausted",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "preparing" => Some(Self::Preparing),
            "insufficient_balance" => Some(Self::InsufficientBalance),
            "awaiting_confirmation" => Some(Self::AwaitingConfirmation),
            "ready" => Some(Self::Ready),
            "completed" => Some(Self::Completed),
            "exhausted" => Some(Self::Exhausted),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Exhausted | Self::Failed | Self::Cancelled | Self::Expired
        )
    }
}

/// Budget envelope summary returned by the API and attached to BenchmarkDetail.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Budget {
    pub id: Uuid,
    pub worker_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub benchmark_id: Option<Uuid>,
    pub funding_mode: String,
    pub cap_micros: i64,
    pub entry_cap_micros: i64,
    pub entry_slots_total: i32,
    pub judge_cap_micros: i64,
    pub judge_slots_total: i32,
    pub judge_slots_used: i32,
    pub spent_micros: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openrouter_balance_micros: Option<i64>,
    pub status: BudgetStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed_at: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Job dispatched to a budget-capable worker via `/v1/worker/claim` (202 Accepted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BudgetJob {
    /// Inspect local policy + reserve cap + check advisory OpenRouter balance.
    Prepare {
        budget_id: Uuid,
        cap_micros: i64,
        entry_cap_micros: i64,
        entry_slots_total: i32,
        judge_cap_micros: i64,
        judge_slots_total: i32,
        expires_at: DateTime<Utc>,
    },
    /// Notify worker that the budget was confirmed by its creator (clears local pre-ready expiry).
    /// Carries cap parameters so a late-delivered confirmation after offline expiry can safely re-reserve.
    Confirm {
        budget_id: Uuid,
        cap_micros: i64,
        entry_cap_micros: i64,
        entry_slots_total: i32,
        judge_cap_micros: i64,
        judge_slots_total: i32,
    },
    /// Notify worker that a budget reached a terminal state so it can release unused local reservation.
    Release {
        budget_id: Uuid,
        status: BudgetStatus,
        spent_micros: i64,
    },
}

/// Worker report for `POST /v1/worker/budgets/{id}/prepared`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetPreparedRequest {
    pub worker_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrouter_balance_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Worker report for `POST /v1/worker/budgets/{id}/synced`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetSyncedRequest {
    pub worker_id: String,
    pub status: BudgetStatus,
}

/// Worker report for `POST /v1/worker/runs/{run_id}/budget-spend`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetSpendRequest {
    pub worker_id: String,
    pub budget_id: Uuid,
    pub key_hash: String,
    pub key_name: String,
    pub limit_micros: i64,
    pub billed_micros: i64,
    #[serde(default)]
    pub revoked: bool,
}
