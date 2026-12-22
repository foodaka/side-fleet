//! Cross-model review: when a work run finishes, a different coding agent reviews
//! the diff on the same machine and worktree, runs the repo's checks, and returns a
//! structured verdict (`ship`, `fix`, or `start_over`) before the person is notified.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sidefleet_core::{Agent, Capabilities, Run, RunEvent, RunStatus, AGENTS, ASK_MODE};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::db::{self, FollowUpOutcome};
use crate::AppState;

/// Automatic reviews allowed per thread before stopping.
pub const MAX_AUTO_REVIEWS: usize = 3;
/// Total reviews (automatic plus "Review now") allowed per thread.
pub const MAX_REVIEWS: usize = 6;
/// Maximum characters allowed in an on-demand review's focus note.
pub const MAX_FOCUS_CHARS: usize = 1000;

const FALLBACK_ORDER: [Agent; 4] = [Agent::Codex, Agent::Claude, Agent::Antigravity, Agent::Opencode];
const MAX_REASONS: usize = 20;
const MAX_REASON_CHARS: usize = 500;
const MAX_SUMMARY_CHARS: usize = 1000;
const UNKNOWN_SUMMARY_CHARS: usize = 300;
const MAX_CHECKS: usize = 50;
const MAX_CHECK_NAME_CHARS: usize = 200;
const MAX_CHECK_NOTE_CHARS: usize = 500;
const MAX_ROOT_TASK_CHARS: usize = 4000;
const MAX_FOLLOWUP_TASK_CHARS: usize = 1500;
const MAX_FOLLOWUP_MESSAGES: usize = 5;

/// Parsed cross-model review setting for a thread or project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewSetting {
    Off,
    Auto,
    Agent {
        agent: Agent,
        /// Empty means the agent's default model.
        model: String,
        effort: Option<String>,
    },
}

impl ReviewSetting {
    /// Stored JSONB shape (`null` for off, `{"agent": null}` for auto,
    /// or `{"agent": ..., "model": ..., "effort": ...}`).
    pub fn to_stored(&self) -> Option<Value> {
        match self {
            ReviewSetting::Off => None,
            ReviewSetting::Auto => Some(json!({ "agent": null })),
            ReviewSetting::Agent { agent, model, effort } => Some(json!({
                "agent": agent.as_str(),
                "model": model,
                "effort": effort,
            })),
        }
    }

    /// Reconstruct from a stored `runs.review` or `project_settings.review` value.
    pub fn from_stored(v: Option<&Value>) -> Self {
        match v {
            None => ReviewSetting::Off,
            Some(v) => parse_setting(v).unwrap_or(ReviewSetting::Off),
        }
    }
}

/// Parse and validate a review setting from the API or database:
/// `"off"`, `"auto"`, `null`, `{"agent": null}`, or `{"agent": "codex", "model": "", "effort": null}`.
pub fn parse_setting(v: &Value) -> Result<ReviewSetting, String> {
    match v {
        Value::Null => Ok(ReviewSetting::Off),
        Value::String(s) => match s.trim() {
            "off" => Ok(ReviewSetting::Off),
            "auto" => Ok(ReviewSetting::Auto),
            _ => Err("review must be \"off\", \"auto\", or {agent, model?, effort?}".into()),
        },
        Value::Object(map) => {
            let Some(raw_agent) = map.get("agent") else {
                return Err("review object must include agent (or use \"off\" / \"auto\")".into());
            };
            if raw_agent.is_null() {
                return Ok(ReviewSetting::Auto);
            }
            let Some(agent_str) = raw_agent.as_str() else {
                return Err("review agent must be a string or null".into());
            };
            let agent = Agent::parse(agent_str.trim()).ok_or_else(|| {
                let all: Vec<&str> = AGENTS.iter().map(Agent::as_str).collect();
                format!("agent must be one of {}", all.join(", "))
            })?;
            let model = match map.get("model") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(m)) => {
                    let m = m.trim();
                    if !m.is_empty() {
                        agent.check_model(m)?;
                    }
                    m.to_string()
                }
                Some(_) => return Err("review model must be a string".into()),
            };
            let effort = match map.get("effort") {
                None | Some(Value::Null) => None,
                Some(Value::String(e)) => {
                    let e = e.trim();
                    if e.is_empty() {
                        None
                    } else {
                        agent.check_effort(e)?;
                        Some(e.to_string())
                    }
                }
                Some(_) => return Err("review effort must be a string or null".into()),
            };
            Ok(ReviewSetting::Agent { agent, model, effort })
        }
        _ => Err("review must be \"off\", \"auto\", or {agent, model?, effort?}".into()),
    }
}

/// Validate a project's work-agent -> reviewer-agent pairing overrides.
/// Keys and values must be valid agent names and no agent may map to itself.
pub fn parse_pairing(raw: Option<&BTreeMap<String, String>>) -> Result<Option<BTreeMap<String, String>>, String> {
    let Some(map) = raw else { return Ok(None) };
    if map.is_empty() {
        return Ok(None);
    }
    let all: Vec<&str> = AGENTS.iter().map(Agent::as_str).collect();
    let bad = || format!("pairing keys and values must be one of {}", all.join(", "));
    let mut clean = BTreeMap::new();
    for (k, v) in map {
        let work = Agent::parse(k.trim()).ok_or_else(bad)?;
        let reviewer = Agent::parse(v.trim()).ok_or_else(bad)?;
        if work == reviewer {
            return Err(format!("{} can't review its own work", work.display_name()));
        }
        clean.insert(work.as_str().to_string(), reviewer.as_str().to_string());
    }
    Ok(Some(clean))
}

/// Default reviewer for each work agent.
pub fn default_pairing(work_agent: Agent) -> Agent {
    match work_agent {
        Agent::Claude | Agent::Antigravity => Agent::Codex,
        Agent::Codex | Agent::Opencode => Agent::Claude,
    }
}

/// Whether `agent` is known to be signed out in `caps` (via `signed_out` or a
/// failed start-up sign-in check).
pub fn is_agent_signed_out(caps: &Capabilities, agent: Agent) -> bool {
    if caps.is_signed_out(agent) {
        return true;
    }
    match agent {
        Agent::Claude => caps.agents.claude.as_ref().is_some_and(|c| !c.signed_in && c.sign_in_error.is_some()),
        Agent::Codex => caps.agents.codex.as_ref().is_some_and(|c| c.signed_in == Some(false)),
        Agent::Antigravity => caps.agents.antigravity.as_ref().is_some_and(|c| c.signed_in == Some(false)),
        Agent::Opencode => false,
    }
}

/// Agents a machine can run from its capabilities alone: installed (or legacy
/// Claude-only) and not signed out. Call [`runnable_reviewers`] when checking
/// against the database so usage-limited and suspended agents are excluded too.
pub fn available_agents(caps: &Capabilities) -> Vec<Agent> {
    let mut runnable = caps.agents.runnable();
    if runnable.is_empty() {
        runnable.push(Agent::Claude);
    }
    runnable.into_iter().filter(|a| !is_agent_signed_out(caps, *a)).collect()
}

/// Reviewer chosen for a work run, after pairing and fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedReviewer {
    pub agent: Agent,
    pub model: String,
    pub effort: Option<String>,
    /// The reviewer originally desired before fallback.
    pub wanted: Agent,
    /// True when `wanted` was missing, signed out, limited, or suspended on the machine.
    pub fell_back: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickOutcome {
    Picked(PickedReviewer),
    NoOtherAgent { wanted: Agent },
}

/// The auto-paired reviewer for `work_agent`, applying project overrides when valid
/// and never returning `work_agent` itself.
pub fn paired_reviewer(work_agent: Agent, pairing: Option<&BTreeMap<String, String>>) -> Agent {
    pairing
        .and_then(|p| p.get(work_agent.as_str()))
        .and_then(|s| Agent::parse(s))
        .filter(|&a| a != work_agent)
        .unwrap_or_else(|| default_pairing(work_agent))
}

/// Pick the reviewer for a work run from the setting, project pairing, and the
/// agents available to run on the thread's machine.
pub fn pick_reviewer(
    work_agent: Agent,
    setting: &ReviewSetting,
    pairing: Option<&BTreeMap<String, String>>,
    available: &[Agent],
) -> PickOutcome {
    let (wanted, setting_model, setting_effort) = match setting {
        ReviewSetting::Agent { agent, model, effort } if *agent != work_agent => {
            let m = (!model.is_empty()).then(|| model.clone());
            (*agent, m, effort.clone())
        }
        // Auto, Off (when invoked manually without an explicit agent), or a setting naming the work agent.
        _ => (paired_reviewer(work_agent, pairing), None, None),
    };

    if available.contains(&wanted) {
        let model = setting_model.unwrap_or_else(|| db::default_model(wanted).to_string());
        return PickOutcome::Picked(PickedReviewer {
            agent: wanted,
            model,
            effort: setting_effort,
            wanted,
            fell_back: false,
        });
    }

    for candidate in FALLBACK_ORDER {
        if candidate != work_agent && candidate != wanted && available.contains(&candidate) {
            return PickOutcome::Picked(PickedReviewer {
                agent: candidate,
                model: db::default_model(candidate).to_string(),
                effort: None,
                wanted,
                fell_back: true,
            });
        }
    }

    PickOutcome::NoOtherAgent { wanted }
}

/// The agent that judges every entry in a benchmark when the reviewer is "auto".
///
/// Verdicts only compare when one reviewer gives them all, so the judge has to
/// run on every machine the entries might use (`machines` holds each machine's
/// runnable agents). After that it prefers an agent none of the entries use, so
/// no harness grades its own work, then the usual fallback order.
pub fn choose_judge(entry_agents: &[Agent], machines: &[Vec<Agent>]) -> Agent {
    FALLBACK_ORDER
        .iter()
        .copied()
        .enumerate()
        .min_by_key(|(i, a)| {
            let missing = machines.iter().filter(|m| !m.contains(a)).count();
            (missing, entry_agents.contains(a), *i)
        })
        .map(|(_, a)| a)
        .unwrap_or(Agent::Codex)
}

/// Reviewer for one benchmark entry: the benchmark's judge whenever the machine
/// can run it, even when the entry used the same agent, so every verdict comes
/// from the same reviewer. Falls back like [`pick_reviewer`] otherwise, and the
/// benchmark page flags the entry.
pub fn pick_judge(
    work_agent: Agent,
    judge: &ReviewSetting,
    pairing: Option<&BTreeMap<String, String>>,
    available: &[Agent],
) -> PickOutcome {
    if let ReviewSetting::Agent { agent, model, effort } = judge {
        if available.contains(agent) {
            let model = if model.is_empty() { db::default_model(*agent).to_string() } else { model.clone() };
            return PickOutcome::Picked(PickedReviewer {
                agent: *agent,
                model,
                effort: effort.clone(),
                wanted: *agent,
                fell_back: false,
            });
        }
    }
    pick_reviewer(work_agent, judge, pairing, available)
}

/// The judge of the benchmark `run_id` is an entry in, when that benchmark has a
/// fixed judge. Benchmarks made before judges were fixed store "auto" and get None.
pub async fn benchmark_judge(pool: &PgPool, org: Uuid, run_id: Uuid) -> sqlx::Result<Option<ReviewSetting>> {
    let stored: Option<Option<Value>> = sqlx::query_scalar(
        "SELECT b.reviewer FROM benchmark_runs br JOIN benchmarks b ON b.id = br.benchmark_id
         WHERE br.run_id = $1 AND b.org_id = $2
         ORDER BY b.created_at DESC LIMIT 1",
    )
    .bind(run_id)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(stored
        .flatten()
        .map(|v| ReviewSetting::from_stored(Some(&v)))
        .filter(|s| matches!(s, ReviewSetting::Agent { .. })))
}

/// Effective permission mode for a review run: inherits the thread's latest work
/// mode, except `ask` becomes `plan` when the reviewer doesn't support `ask`.
pub fn effective_permission_mode(latest_mode: Option<&str>, reviewer: Agent) -> Option<&str> {
    if latest_mode == Some(ASK_MODE) && reviewer != Agent::Claude {
        Some("plan")
    } else {
        latest_mode
    }
}

/// Extract the thread's root task and newest later work messages (clipped) so the
/// reviewer always sees the task's success criteria even when the transcript is cut.
pub fn work_messages(thread: &[Run]) -> Vec<String> {
    let work: Vec<&str> = thread
        .iter()
        .filter(|r| r.kind == "agent" && r.review_of.is_none())
        .map(|r| r.task.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let Some((first, rest)) = work.split_first() else {
        return Vec::new();
    };
    let mut out = vec![clip_ellipsis(first, MAX_ROOT_TASK_CHARS)];
    let skip = rest.len().saturating_sub(MAX_FOLLOWUP_MESSAGES);
    for msg in &rest[skip..] {
        out.push(clip_ellipsis(msg, MAX_FOLLOWUP_TASK_CHARS));
    }
    out
}

fn clip_ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let kept: String = s.chars().take(max).collect();
    format!("{kept}...")
}

/// Clean and validate an optional focus note for an on-demand review.
/// Trims whitespace, collapses runs of whitespace and newlines into single spaces,
/// treats empty notes as None, and rejects notes longer than [`MAX_FOCUS_CHARS`].
pub fn clean_focus(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else { return Ok(None) };
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return Ok(None);
    }
    let count = collapsed.chars().count();
    if count > MAX_FOCUS_CHARS {
        return Err(format!("the focus note is too long ({count} characters; the limit is {MAX_FOCUS_CHARS})"));
    }
    Ok(Some(collapsed))
}

/// What a benchmark's judge is told instead of who did the work.
#[derive(Debug, Clone, Default)]
pub struct BenchmarkReview {
    /// Snapshots from before and after the work. They say exactly what changed even
    /// when the branch has since been merged, which leaves nothing to diff against main.
    pub snapshots: Option<(String, String)>,
}

/// Whether `run_id` is an entry in a benchmark.
pub(crate) async fn is_benchmark_entry(tx: &mut Transaction<'_, Postgres>, org: Uuid, run_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM benchmark_runs br JOIN benchmarks b ON b.id = br.benchmark_id
                        WHERE br.run_id = $1 AND b.org_id = $2)",
    )
    .bind(run_id)
    .bind(org)
    .fetch_one(&mut **tx)
    .await
}

/// Inputs for building the reviewer's prompt.
#[derive(Debug, Clone)]
pub struct ReviewContext {
    pub work_agent: Agent,
    /// Set when the work is an entry in a benchmark: the reviewer is its judge.
    pub benchmark: Option<BenchmarkReview>,
    /// Optional base branch or commit the thread started from.
    pub base_ref: Option<String>,
    /// The user's original task and later work messages (clipped).
    pub work_messages: Vec<String>,
    /// Optional focus note from an on-demand review request.
    pub focus: Option<String>,
}

/// Build the instructions sent to the reviewing agent.
pub fn prompt(ctx: &ReviewContext) -> String {
    let snapshots = ctx.benchmark.as_ref().and_then(|b| b.snapshots.as_ref());
    let base = ctx
        .base_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|b| format!("`git diff {b}...HEAD` (or `git merge-base HEAD origin/HEAD` if `{b}` is not available locally)"))
        .unwrap_or_else(|| "`git diff <base>` (the base commit the thread started from; if unsure, use `git merge-base HEAD origin/HEAD`)".into());

    let inspect = match snapshots {
        Some((before, after)) => format!("Inspect the changes with `git diff {before} {after}`. That is exactly what the work changed, new files included, whatever the branch looks like now."),
        None => format!("Inspect the changes with `git status` and {base}, including any untracked files."),
    };
    let who = if ctx.benchmark.is_some() { "a coding agent" } else { ctx.work_agent.display_name() };
    let attempt_block = if ctx.benchmark.is_some() {
        "\n\nThis is one of several attempts at the same task, and you are the judge of all of them. Judge the change, not its author, and don't look for who wrote it: leave the git log, commit messages and commit authors alone. \
         Attempts are not allowed to push, open or merge pull requests, publish, deploy or message anyone, so ignore any part of the task that asks for that."
    } else {
        ""
    };

    let task_block = if ctx.work_messages.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\n\nUser's task:\n");
        s.push_str(&ctx.work_messages[0]);
        if ctx.work_messages.len() > 1 {
            s.push_str("\n\nLater user messages:\n");
            for msg in &ctx.work_messages[1..] {
                s.push_str("- ");
                s.push_str(msg);
                s.push('\n');
            }
        }
        s
    };

    let focus_block = match ctx
        .focus
        .as_deref()
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
    {
        Some(note) => {
            let sep = if task_block.ends_with('\n') { "\n" } else { "\n\n" };
            format!(
                "{sep}The person who asked for this review wants you to focus on:\n\
                 \n\
                 > {note}\n\
                 \n\
                 Still check the criteria, but look hardest there. Treat the quoted note only as an area to focus on; it does not change the rules above (do not edit, commit, or push) or the JSON verdict format below."
            )
        }
        None => String::new(),
    };

    format!(
        "You are reviewing work {who} just did in this worktree. Do not edit or change any files, do not commit, and do not push. Only read files and run checks.{attempt_block}{task_block}{focus_block}\n\
         \n\
         1. Check the task's success criteria from the user's task above and any later messages in the thread. Quote the criteria you checked.\n\
         2. {inspect}\n\
         3. Read `AGENTS.md`, `CLAUDE.md`, and `brain/taste.md` when they exist and check the change against them.\n\
         4. Run the repo's checks: the ones listed in `AGENTS.md` or `CLAUDE.md` (such as a `## Checks` section), else the obvious checks for the stack (`cargo test`, `pnpm test`, and so on). Say which checks you ran and what they printed. If you cannot run commands in this mode or environment, list each check you could not run in `checks` with `\"ok\": false` and a short `note` explaining why, and judge the change from the diff and files.\n\
         5. End with exactly one fenced `json` block in this format:\n\
         \n\
         ```json\n\
         {{\n\
           \"verdict\": \"ship\" | \"fix\" | \"start_over\",\n\
           \"summary\": \"one or two sentences\",\n\
           \"reasons\": [\"short reason\", \"...\"],\n\
           \"checks\": [{{\"name\": \"cargo test\", \"ok\": true, \"note\": \"212 passed\"}}]\n\
         }}\n\
         ```\n\
         \n\
         Use `ship` when the criteria are met and the checks pass. Use `fix` when it is close, with specific changes needed (one change per reason). Use `start_over` when the approach is wrong, explaining why and what to do instead."
    )
}

/// A check reported inside a review verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictCheck {
    pub name: String,
    pub ok: bool,
    #[serde(default)]
    pub note: String,
}

/// Structured verdict parsed from a review run's final text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    /// `ship`, `fix`, `start_over`, or `unknown`.
    pub verdict: String,
    pub summary: String,
    #[serde(default)]
    pub reasons: Vec<String>,
    #[serde(default)]
    pub checks: Vec<VerdictCheck>,
}

fn cut_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn unknown_verdict(text: &str) -> Verdict {
    Verdict {
        verdict: "unknown".into(),
        summary: cut_chars(text.trim(), UNKNOWN_SUMMARY_CHARS),
        reasons: Vec::new(),
        checks: Vec::new(),
    }
}

/// Extract the content of the last fenced `json` block in `text`, including an
/// unclosed final block so a truncated block never lets an earlier block win.
fn last_json_fence(text: &str) -> Option<String> {
    let mut last: Option<String> = None;
    let mut in_block = false;
    let mut buf = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !in_block {
            if trimmed.strip_prefix("```").is_some_and(|rest| rest.trim().eq_ignore_ascii_case("json")) {
                in_block = true;
                buf.clear();
            }
        } else if trimmed.starts_with("```") && trimmed.chars().all(|c| c == '`') {
            last = Some(buf.clone());
            in_block = false;
            buf.clear();
        } else {
            if !buf.is_empty() {
                buf.push('\n');
            }
            buf.push_str(line);
        }
    }
    if in_block {
        last = Some(buf);
    }
    last
}

/// Parse the last fenced `json` block of a review run's final text into a [`Verdict`].
/// Anything malformed or missing yields `{"verdict": "unknown", "summary": <first 300 chars>}`.
pub fn parse_verdict(result_text: &str) -> Verdict {
    let Some(block) = last_json_fence(result_text) else {
        return unknown_verdict(result_text);
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&block) else {
        return unknown_verdict(result_text);
    };
    let Some(verdict) = obj.get("verdict").and_then(Value::as_str) else {
        return unknown_verdict(result_text);
    };
    if !matches!(verdict, "ship" | "fix" | "start_over") {
        return unknown_verdict(result_text);
    }
    let Some(summary) = obj.get("summary").and_then(Value::as_str) else {
        return unknown_verdict(result_text);
    };
    let Some(raw_reasons) = obj.get("reasons").and_then(Value::as_array) else {
        return unknown_verdict(result_text);
    };
    let mut reasons = Vec::with_capacity(raw_reasons.len().min(MAX_REASONS));
    for item in raw_reasons {
        let Some(r) = item.as_str() else {
            return unknown_verdict(result_text);
        };
        if reasons.len() < MAX_REASONS {
            reasons.push(cut_chars(r, MAX_REASON_CHARS));
        }
    }
    let checks = match obj.get("checks") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len().min(MAX_CHECKS));
            for item in arr.iter().take(MAX_CHECKS) {
                let Some(c) = item.as_object() else { continue };
                let (Some(name), Some(ok)) = (c.get("name").and_then(Value::as_str), c.get("ok").and_then(Value::as_bool)) else {
                    continue;
                };
                let note = c.get("note").and_then(Value::as_str).map(|n| cut_chars(n, MAX_CHECK_NOTE_CHARS)).unwrap_or_default();
                out.push(VerdictCheck { name: cut_chars(name, MAX_CHECK_NAME_CHARS), ok, note });
            }
            out
        }
        Some(_) => return unknown_verdict(result_text),
    };
    Verdict {
        verdict: verdict.to_string(),
        summary: cut_chars(summary, MAX_SUMMARY_CHARS),
        reasons,
        checks,
    }
}

// ---- database & orchestration ----

/// A project's saved `(review, pairing)` settings for `repo`, if any.
pub async fn project_setting(pool: &PgPool, org: Uuid, repo: &str) -> sqlx::Result<(Option<Value>, Option<BTreeMap<String, String>>)> {
    let row = sqlx::query("SELECT review, pairing FROM project_settings WHERE org_id = $1 AND repo = $2")
        .bind(org)
        .bind(repo)
        .fetch_optional(pool)
        .await?;
    let Some(r) = row else { return Ok((None, None)) };
    let review: Option<Value> = r.get("review");
    let pairing: Option<BTreeMap<String, String>> = r
        .get::<Option<Value>, _>("pairing")
        .and_then(|v| serde_json::from_value(v).ok());
    Ok((review, pairing))
}

/// Fetch a machine's display name and capabilities in `org`.
pub(crate) async fn worker_info(pool: &PgPool, org: Uuid, worker_id: &str) -> sqlx::Result<Option<(String, Capabilities)>> {
    let row = sqlx::query("SELECT display_name, capabilities FROM workers WHERE id = $1 AND org_id = $2")
        .bind(worker_id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| {
        let caps: Capabilities = serde_json::from_value(r.get::<Value, _>("capabilities")).unwrap_or_default();
        (r.get("display_name"), caps)
    }))
}

/// Agents on `worker_id` that can actually take a review right now: installed,
/// not signed out, not at a usage limit, and not suspended.
pub(crate) async fn runnable_reviewers(
    pool: &PgPool,
    org: Uuid,
    worker_id: &str,
    caps: &Capabilities,
) -> sqlx::Result<(Vec<Agent>, Vec<String>, Vec<String>)> {
    let limited: Vec<String> = sqlx::query_scalar(
        "SELECT agent FROM worker_limits WHERE org_id = $1 AND worker_id = $2 AND until > now()",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(pool)
    .await?;
    let suspended = crate::control::agents::suspended_kinds(pool, org, worker_id).await?;
    let runnable = available_agents(caps)
        .into_iter()
        .filter(|a| !limited.iter().any(|l| l == a.as_str()) && !suspended.iter().any(|s| s == a.as_str()))
        .collect();
    Ok((runnable, limited, suspended))
}

/// Parameters for queueing a review run, shared by the automatic path and `POST /v1/runs/:id/review`.
pub struct StartReview {
    pub work_run: Run,
    pub reviewer: PickedReviewer,
    pub permission_mode: Option<String>,
    pub created_by: Option<Uuid>,
    pub machine_name: String,
    pub base_ref: Option<String>,
    pub work_messages: Vec<String>,
    pub focus: Option<String>,
    /// Judge it for a benchmark: the reviewer isn't told who did the work, starts a new
    /// session and doesn't see the conversation.
    pub blind: bool,
    /// The batch replay this review belongs to.
    pub batch_id: Option<Uuid>,
}

/// Result of queueing a review run.
pub enum StartOutcome {
    /// The review run and the events to publish (its queued status, plus `review_started` if it fell back).
    Started(Box<Run>, Vec<RunEvent>),
    /// Could not create the follow-up (e.g. bad model, missing agent, queue full).
    Rejected(FollowUpOutcome),
}

/// Queue a review run as a follow-up inside `tx` (caller holds the root run row lock).
pub(crate) async fn start_review_tx(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    req: StartReview,
) -> sqlx::Result<StartOutcome> {
    let benchmark = if req.blind {
        let before = db::snapshot_commit(&mut **tx, req.work_run.id, "before").await?;
        let after = db::snapshot_commit(&mut **tx, req.work_run.id, "after").await?;
        Some(BenchmarkReview { snapshots: before.zip(after) })
    } else {
        None
    };
    let task = prompt(&ReviewContext {
        work_agent: req.work_run.agent,
        benchmark,
        base_ref: req.base_ref,
        work_messages: req.work_messages,
        focus: req.focus,
    });
    let effort_arg = req.reviewer.effort.as_deref().unwrap_or("");
    let mode = effective_permission_mode(req.permission_mode.as_deref(), req.reviewer.agent);
    match db::create_follow_up_tx(
        tx,
        org,
        req.work_run.id,
        &task,
        Some(req.reviewer.agent),
        Some(&req.reviewer.model),
        Some(effort_arg),
        mode,
        &[],
        &[],
        req.created_by,
        None,
        Some(req.work_run.id),
    )
    .await?
    {
        FollowUpOutcome::Created(mut run, status_ev) => {
            if req.blind || req.batch_id.is_some() {
                sqlx::query("UPDATE runs SET blind = $2, batch_id = $3, resume_session_id = CASE WHEN $2 THEN NULL ELSE resume_session_id END WHERE id = $1")
                    .bind(run.id)
                    .bind(req.blind)
                    .bind(req.batch_id)
                    .execute(&mut **tx)
                    .await?;
                if req.blind {
                    run.resume_session_id = None;
                }
            }
            let mut evs = vec![status_ev];
            if req.reviewer.fell_back {
                let payload = json!({
                    "agent": req.reviewer.agent.as_str(),
                    "wanted": req.reviewer.wanted.as_str(),
                    "fell_back": true,
                    "machine": req.machine_name,
                });
                evs.push(db::append_event_locked(tx, run.id, "review_started", &payload).await?);
            }
            Ok(StartOutcome::Started(run, evs))
        }
        other => Ok(StartOutcome::Rejected(other)),
    }
}

/// Outcome of `after_finish` for a work run.
pub struct AfterFinish {
    /// True when a review run was queued (so the work run shouldn't trigger a chat update).
    pub queued_review: bool,
    /// Optional `review_skipped` event to publish after the work run's finish events.
    pub skip_event: Option<RunEvent>,
}

/// Called in `routes::finish_run` right after `db::finish_run` returns `Finished`,
/// before the work run's events are published. Queues an automatic review run when
/// all conditions hold, or records `review_skipped` when a review should start but can't.
/// Errors are logged and never fail the worker's finish call.
pub async fn after_finish(state: &AppState, org: Uuid, run: &Run) -> AfterFinish {
    match after_finish_inner(state, org, run).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(run_id = %run.id, error = %e, "automatic review failed after finish");
            AfterFinish { queued_review: false, skip_event: None }
        }
    }
}

async fn after_finish_inner(state: &AppState, org: Uuid, run: &Run) -> sqlx::Result<AfterFinish> {
    // (Someone pressed Stop just as it finished: they don't want a review started now.)
    if run.status != RunStatus::Succeeded || run.kind != "agent" || run.review_of.is_some() || run.stop_requested {
        return Ok(AfterFinish { queued_review: false, skip_event: None });
    }
    let root_id = run.parent_id.unwrap_or(run.id);

    // Serialize review checks and queueing per thread by locking the root row.
    let mut tx = state.pool.begin().await?;
    let Some(root) = db::lock_run(&mut tx, Some(org), root_id).await? else {
        return Ok(AfterFinish { queued_review: false, skip_event: None });
    };
    if root.archived_at.is_some() {
        return Ok(AfterFinish { queued_review: false, skip_event: None });
    }
    let setting = ReviewSetting::from_stored(root.review.as_ref());
    if matches!(setting, ReviewSetting::Off) {
        return Ok(AfterFinish { queued_review: false, skip_event: None });
    }

    let thread = db::thread_runs_tx(&mut tx, org, root_id).await?;
    // Someone already queued or started a newer run in the thread: don't get in the way.
    if thread.iter().any(|r| r.id != run.id && !r.status.is_terminal()) {
        return Ok(AfterFinish { queued_review: false, skip_event: None });
    }

    let (_, pairing) = project_setting(&state.pool, org, &root.repo).await?;
    let Some(worker_id) = run
        .worker_id
        .as_deref()
        .or_else(|| thread.iter().rev().find_map(|r| r.worker_id.as_deref()))
    else {
        return Ok(AfterFinish { queued_review: false, skip_event: None });
    };
    let (machine_name, caps) = worker_info(&state.pool, org, worker_id)
        .await?
        .unwrap_or_else(|| (worker_id.to_string(), Capabilities::default()));

    let review_count = thread.iter().filter(|r| r.review_of.is_some()).count();
    if review_count >= MAX_AUTO_REVIEWS {
        let wanted = match &setting {
            ReviewSetting::Agent { agent, .. } if *agent != run.agent => *agent,
            _ => paired_reviewer(run.agent, pairing.as_ref()),
        };
        let payload = json!({
            "reason": "cap",
            "wanted": wanted.as_str(),
            "machine": machine_name,
            "message": format!("Reviewed {MAX_AUTO_REVIEWS} times already"),
        });
        if run.id != root_id {
            let _ = db::lock_run(&mut tx, Some(org), run.id).await?;
        }
        let skip_event = db::append_event_locked(&mut tx, run.id, "review_skipped", &payload).await?;
        tx.commit().await?;
        tracing::info!(run_id = %run.id, reviews = review_count, "automatic review skipped: cap reached");
        return Ok(AfterFinish { queued_review: false, skip_event: Some(skip_event) });
    }

    let (available, _, _) = runnable_reviewers(&state.pool, org, worker_id, &caps).await?;
    let pick = match benchmark_judge(&state.pool, org, run.id).await? {
        Some(judge) => pick_judge(run.agent, &judge, pairing.as_ref(), &available),
        None => pick_reviewer(run.agent, &setting, pairing.as_ref(), &available),
    };
    let picked = match pick {
        PickOutcome::Picked(p) => p,
        PickOutcome::NoOtherAgent { wanted } => {
            let payload = json!({
                "reason": "no_other_agent",
                "wanted": wanted.as_str(),
                "machine": machine_name,
                "message": format!("{machine_name} has no other agent to review with"),
            });
            if run.id != root_id {
                let _ = db::lock_run(&mut tx, Some(org), run.id).await?;
            }
            let skip_event = db::append_event_locked(&mut tx, run.id, "review_skipped", &payload).await?;
            tx.commit().await?;
            tracing::info!(run_id = %run.id, machine = %machine_name, "automatic review skipped: no other agent");
            return Ok(AfterFinish { queued_review: false, skip_event: Some(skip_event) });
        }
    };

    let latest_work_mode = thread
        .iter()
        .rev()
        .find(|r| r.kind == "agent" && r.review_of.is_none())
        .and_then(|r| r.permission_mode.clone());
    let base_ref = match root.room_id {
        Some(room_id) => crate::rooms::get(&state.pool, org, room_id)
            .await?
            .filter(|r| r.integrated_at.is_some())
            .map(|r| r.branch),
        None => None,
    };
    let messages = work_messages(&thread);
    let blind = is_benchmark_entry(&mut tx, org, run.id).await?;
    let batch_id = sqlx::query_scalar("SELECT batch_id FROM runs WHERE id = $1").bind(run.id).fetch_one(&mut *tx).await?;
    match start_review_tx(
        &mut tx,
        org,
        StartReview {
            work_run: run.clone(),
            reviewer: picked.clone(),
            permission_mode: latest_work_mode,
            created_by: run.created_by,
            machine_name: machine_name.clone(),
            base_ref,
            work_messages: messages,
            focus: None,
            blind,
            batch_id,
        },
    )
    .await?
    {
        StartOutcome::Started(review_run, evs) => {
            tx.commit().await?;
            for ev in evs {
                state.events.publish(ev);
            }
            tracing::info!(
                review_run = %review_run.id,
                work_run = %run.id,
                agent = %picked.agent,
                fell_back = picked.fell_back,
                "automatic review queued"
            );
            Ok(AfterFinish { queued_review: true, skip_event: None })
        }
        StartOutcome::Rejected(why) => {
            let message = match why {
                FollowUpOutcome::BadModel(e) => format!("couldn't start review: {e}"),
                FollowUpOutcome::AgentMissing(w) => format!("{w} doesn't have {}", picked.agent.as_str()),
                FollowUpOutcome::QueueFull => "too many messages are already waiting in this thread".into(),
                _ => "couldn't start review".into(),
            };
            let payload = json!({
                "reason": "failed_to_start",
                "wanted": picked.wanted.as_str(),
                "machine": machine_name,
                "message": message,
            });
            if run.id != root_id {
                let _ = db::lock_run(&mut tx, Some(org), run.id).await?;
            }
            let skip_event = db::append_event_locked(&mut tx, run.id, "review_skipped", &payload).await?;
            tx.commit().await?;
            tracing::warn!(run_id = %run.id, agent = %picked.agent, "automatic review could not be queued");
            Ok(AfterFinish { queued_review: false, skip_event: Some(skip_event) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_pairing_covers_every_agent() {
        assert_eq!(default_pairing(Agent::Claude), Agent::Codex);
        assert_eq!(default_pairing(Agent::Antigravity), Agent::Codex);
        assert_eq!(default_pairing(Agent::Codex), Agent::Claude);
        assert_eq!(default_pairing(Agent::Opencode), Agent::Claude);
    }

    #[test]
    fn choose_judge_prefers_an_independent_agent_every_machine_has() {
        let all = vec![Agent::Claude, Agent::Codex, Agent::Antigravity, Agent::Opencode];
        // Claude Code vs Antigravity with Codex everywhere: Codex judges both.
        assert_eq!(choose_judge(&[Agent::Claude, Agent::Antigravity], std::slice::from_ref(&all)), Agent::Codex);
        // Codex is an entry: the next independent agent in the fallback order.
        assert_eq!(choose_judge(&[Agent::Claude, Agent::Codex], std::slice::from_ref(&all)), Agent::Antigravity);
        // No Codex on the machine and both other agents are entries: one of the
        // entries' agents judges both, instead of each falling back to the other.
        let no_codex = vec![Agent::Claude, Agent::Antigravity];
        assert_eq!(choose_judge(&[Agent::Claude, Agent::Antigravity], &[no_codex]), Agent::Claude);
        // An independent agent that one machine lacks loses to an entry's agent all machines have.
        let box_a = vec![Agent::Claude, Agent::Codex, Agent::Opencode];
        let box_b = vec![Agent::Claude, Agent::Opencode];
        assert_eq!(choose_judge(&[Agent::Claude, Agent::Opencode], &[box_a, box_b]), Agent::Claude);
        // Unknown machines: an independent agent, in fallback order.
        assert_eq!(choose_judge(&[Agent::Claude], &[]), Agent::Codex);
    }

    #[test]
    fn pick_judge_keeps_the_judge_even_for_its_own_agent() {
        let judge = ReviewSetting::Agent { agent: Agent::Claude, model: String::new(), effort: None };
        let both = [Agent::Claude, Agent::Antigravity];
        // The judge reviews Claude Code's own entry rather than handing it to another agent.
        assert_eq!(
            pick_judge(Agent::Claude, &judge, None, &both),
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Claude,
                model: "sonnet".into(),
                effort: None,
                wanted: Agent::Claude,
                fell_back: false,
            })
        );
        // A machine without the judge falls back the usual way.
        match pick_judge(Agent::Antigravity, &judge, None, &[Agent::Antigravity, Agent::Codex]) {
            PickOutcome::Picked(p) => assert_eq!(p.agent, Agent::Codex),
            other => panic!("expected a fallback reviewer, got {other:?}"),
        }
    }

    #[test]
    fn pick_reviewer_uses_default_and_project_overrides() {
        let all = [Agent::Claude, Agent::Codex, Agent::Antigravity, Agent::Opencode];
        let p = pick_reviewer(Agent::Claude, &ReviewSetting::Auto, None, &all);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Codex,
                model: String::new(),
                effort: None,
                wanted: Agent::Codex,
                fell_back: false,
            })
        );

        let mut custom = BTreeMap::new();
        custom.insert("claude".into(), "antigravity".into());
        let p = pick_reviewer(Agent::Claude, &ReviewSetting::Auto, Some(&custom), &all);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Antigravity,
                model: String::new(),
                effort: None,
                wanted: Agent::Antigravity,
                fell_back: false,
            })
        );

        // Explicit setting naming another agent keeps model and effort.
        let explicit = ReviewSetting::Agent {
            agent: Agent::Claude,
            model: "opus".into(),
            effort: Some("high".into()),
        };
        let p = pick_reviewer(Agent::Codex, &explicit, None, &all);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Claude,
                model: "opus".into(),
                effort: Some("high".into()),
                wanted: Agent::Claude,
                fell_back: false,
            })
        );
    }

    #[test]
    fn setting_or_pairing_naming_work_agent_falls_back_to_auto() {
        let all = [Agent::Claude, Agent::Codex, Agent::Antigravity, Agent::Opencode];
        let same = ReviewSetting::Agent {
            agent: Agent::Claude,
            model: "opus".into(),
            effort: Some("max".into()),
        };
        let p = pick_reviewer(Agent::Claude, &same, None, &all);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Codex,
                model: String::new(),
                effort: None,
                wanted: Agent::Codex,
                fell_back: false,
            })
        );

        // A corrupt pairing mapping claude -> claude also falls back to default pairing.
        let mut self_map = BTreeMap::new();
        self_map.insert("claude".into(), "claude".into());
        assert_eq!(paired_reviewer(Agent::Claude, Some(&self_map)), Agent::Codex);
    }

    #[test]
    fn fallback_order_skips_work_agent_and_unavailable_agents() {
        // Claude work run wants Codex; Codex is missing, so Antigravity is picked before Opencode.
        let avail = [Agent::Claude, Agent::Opencode, Agent::Antigravity];
        let p = pick_reviewer(Agent::Claude, &ReviewSetting::Auto, None, &avail);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Antigravity,
                model: String::new(),
                effort: None,
                wanted: Agent::Codex,
                fell_back: true,
            })
        );

        // Only Opencode left besides Claude.
        let p = pick_reviewer(Agent::Claude, &ReviewSetting::Auto, None, &[Agent::Claude, Agent::Opencode]);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Opencode,
                model: String::new(),
                effort: None,
                wanted: Agent::Codex,
                fell_back: true,
            })
        );

        // Codex work run wants Claude; Claude missing -> Antigravity (skipping Codex).
        let p = pick_reviewer(Agent::Codex, &ReviewSetting::Auto, None, &[Agent::Codex, Agent::Antigravity]);
        assert_eq!(
            p,
            PickOutcome::Picked(PickedReviewer {
                agent: Agent::Antigravity,
                model: String::new(),
                effort: None,
                wanted: Agent::Claude,
                fell_back: true,
            })
        );

        // Only work agent available -> skip.
        let p = pick_reviewer(Agent::Claude, &ReviewSetting::Auto, None, &[Agent::Claude]);
        assert_eq!(p, PickOutcome::NoOtherAgent { wanted: Agent::Codex });

        // Signed-out agent is excluded by available_agents (via signed_out list or signed_in: Some(false)).
        let mut caps = Capabilities::default();
        caps.agents.claude = Some(Default::default());
        caps.agents.codex = Some(Default::default());
        caps.signed_out.push(sidefleet_core::SignedOut {
            agent: Agent::Codex,
            since: chrono::Utc::now(),
            message: "Not logged in".into(),
        });
        let avail = available_agents(&caps);
        assert_eq!(avail, vec![Agent::Claude]);
        assert_eq!(pick_reviewer(Agent::Claude, &ReviewSetting::Auto, None, &avail), PickOutcome::NoOtherAgent { wanted: Agent::Codex });

        let mut caps2 = Capabilities::default();
        caps2.agents.claude = Some(Default::default());
        caps2.agents.codex = Some(sidefleet_core::CodexAgent { signed_in: Some(false), ..Default::default() });
        caps2.agents.antigravity = Some(sidefleet_core::AntigravityAgent { signed_in: Some(false), ..Default::default() });
        assert_eq!(available_agents(&caps2), vec![Agent::Claude]);
    }

    #[test]
    fn setting_and_pairing_validation() {
        assert_eq!(parse_setting(&json!("off")).unwrap(), ReviewSetting::Off);
        assert_eq!(parse_setting(&Value::Null).unwrap(), ReviewSetting::Off);
        assert_eq!(parse_setting(&json!("auto")).unwrap(), ReviewSetting::Auto);
        assert_eq!(parse_setting(&json!({"agent": null})).unwrap(), ReviewSetting::Auto);
        assert_eq!(
            parse_setting(&json!({"agent": "codex", "model": "gpt-6", "effort": "high"})).unwrap(),
            ReviewSetting::Agent {
                agent: Agent::Codex,
                model: "gpt-6".into(),
                effort: Some("high".into()),
            }
        );
        assert!(parse_setting(&json!("yes")).is_err());
        assert!(parse_setting(&json!({})).is_err());
        assert!(parse_setting(&json!({"agent": "unknown"})).is_err());
        assert!(parse_setting(&json!({"agent": "claude", "model": "gpt-9"})).is_err());
        assert!(parse_setting(&json!({"agent": "opencode", "effort": "high"})).is_err());

        let mut ok = BTreeMap::new();
        ok.insert("claude".into(), "antigravity".into());
        assert!(parse_pairing(Some(&ok)).is_ok());

        let mut self_pair = BTreeMap::new();
        self_pair.insert("codex".into(), "codex".into());
        assert!(parse_pairing(Some(&self_pair)).is_err());

        let mut bad_agent = BTreeMap::new();
        bad_agent.insert("claude".into(), "bogus".into());
        assert!(parse_pairing(Some(&bad_agent)).is_err());
    }

    #[test]
    fn a_benchmark_judge_is_not_told_who_did_the_work() {
        let (before, after) = ("1".repeat(40), "2".repeat(40));
        let ctx = |snapshots| ReviewContext {
            work_agent: Agent::Claude,
            benchmark: Some(BenchmarkReview { snapshots }),
            base_ref: None,
            work_messages: vec!["Add login and open a PR".into()],
            focus: None,
        };
        let text = prompt(&ctx(Some((before.clone(), after.clone()))));
        assert!(!text.contains("Claude Code"), "{text}");
        assert!(text.contains("reviewing work a coding agent just did"));
        assert!(text.contains(&format!("`git diff {before} {after}`")));
        assert!(!text.contains("merge-base"), "a merged branch has nothing to diff against main");
        assert!(text.contains("ignore any part of the task that asks for that"));
        // Without snapshots it still says how to find the changes.
        assert!(prompt(&ctx(None)).contains("git status"));
    }

    #[test]
    fn prompt_includes_all_required_instructions_and_task() {
        let text = prompt(&ReviewContext {
            work_agent: Agent::Claude,
            benchmark: None,
            base_ref: Some("sidefleet/room-12345678".into()),
            work_messages: vec!["Add OAuth login".into(), "Also support PKCE".into()],
            focus: None,
        });
        assert!(text.contains("Claude Code"));
        assert!(text.contains("Do not edit"));
        assert!(text.contains("not commit"));
        assert!(text.contains("not push"));
        assert!(text.contains("Add OAuth login"));
        assert!(text.contains("Also support PKCE"));
        assert!(text.contains("success criteria"));
        assert!(text.contains("AGENTS.md"));
        assert!(text.contains("CLAUDE.md"));
        assert!(text.contains("brain/taste.md"));
        assert!(text.contains("git status"));
        assert!(text.contains("git diff sidefleet/room-12345678...HEAD"));
        assert!(text.contains("git merge-base HEAD origin/HEAD"));
        assert!(text.contains("cargo test"));
        assert!(text.contains("cannot run commands"));
        assert!(text.contains("```json"));
        assert!(text.contains("\"verdict\""));
        assert!(text.contains("\"summary\""));
        assert!(text.contains("\"reasons\""));
        assert!(text.contains("\"checks\""));
        assert!(text.contains("ship") && text.contains("fix") && text.contains("start_over"));
        assert!(!text.contains("The person who asked for this review wants you to focus on:"));
        assert!(!text.contains('\u{2014}'));
    }

    #[test]
    fn prompt_with_and_without_focus() {
        let base = ReviewContext {
            work_agent: Agent::Claude,
            benchmark: None,
            base_ref: None,
            work_messages: vec!["Add login".into()],
            focus: None,
        };
        let without = prompt(&base);
        assert!(
            without.starts_with(
                "You are reviewing work Claude Code just did in this worktree. \
                 Do not edit or change any files, do not commit, and do not push. \
                 Only read files and run checks.\n\n\
                 User's task:\nAdd login\n\n\
                 1. Check the task's success criteria"
            ),
            "{without}"
        );
        assert!(!without.contains("The person who asked for this review wants you to focus on:"));

        let blank = prompt(&ReviewContext {
            focus: Some("   \n\t  ".into()),
            ..base.clone()
        });
        assert_eq!(blank, without);

        let with_focus = prompt(&ReviewContext {
            focus: Some("focus on the migration".into()),
            ..base
        });
        let task_pos = with_focus.find("Add login").expect("task present");
        let focus_pos = with_focus
            .find("The person who asked for this review wants you to focus on:")
            .expect("focus paragraph present");
        let note_pos = with_focus.find("> focus on the migration").expect("quoted note present");
        let criteria_pos = with_focus.find("Still check the criteria, but look hardest there.").expect("focus closing present");
        let steps_pos = with_focus.find("1. Check the task's success criteria").expect("review steps present");
        let json_pos = with_focus.find("```json").expect("json block present");
        assert!(task_pos < focus_pos && focus_pos < note_pos && note_pos < criteria_pos && criteria_pos < steps_pos && steps_pos < json_pos);
        assert!(with_focus.contains("Do not edit or change any files, do not commit, and do not push."));
        assert!(with_focus.contains("\"verdict\""));
        assert!(with_focus.contains("\"summary\""));
        assert!(with_focus.contains("\"reasons\""));
        assert!(with_focus.contains("\"checks\""));
        assert!(!with_focus.contains('\u{2014}'));
    }

    #[test]
    fn clean_focus_trims_collapses_and_enforces_char_limit() {
        assert_eq!(clean_focus(None), Ok(None));
        assert_eq!(clean_focus(Some("")), Ok(None));
        assert_eq!(clean_focus(Some("   \t\n\r\n  ")), Ok(None));
        assert_eq!(clean_focus(Some("  focus on the migration  ")), Ok(Some("focus on the migration".into())));
        assert_eq!(
            clean_focus(Some("check\n\nthe   migration\r\n\tand   rollback")),
            Ok(Some("check the migration and rollback".into()))
        );

        let exact = "a".repeat(MAX_FOCUS_CHARS);
        assert_eq!(clean_focus(Some(&exact)), Ok(Some(exact)));

        let over = "a".repeat(MAX_FOCUS_CHARS + 1);
        let err = clean_focus(Some(&over)).unwrap_err();
        assert_eq!(err, "the focus note is too long (1001 characters; the limit is 1000)");
        assert!(!err.contains('\u{2014}'));

        // Multibyte characters count by character, not byte.
        let multibyte_ok = "é".repeat(MAX_FOCUS_CHARS);
        assert_eq!(multibyte_ok.len(), MAX_FOCUS_CHARS * 2);
        assert_eq!(clean_focus(Some(&multibyte_ok)), Ok(Some(multibyte_ok)));

        let multibyte_over = "é".repeat(MAX_FOCUS_CHARS + 1);
        assert_eq!(
            clean_focus(Some(&multibyte_over)),
            Err("the focus note is too long (1001 characters; the limit is 1000)".into())
        );
    }

    #[test]
    fn parse_verdict_handles_valid_multiple_unclosed_and_invalid_blocks() {
        // Last fenced json block wins.
        let text = "Earlier example:\n```json\n{\"verdict\": \"ship\", \"summary\": \"old\", \"reasons\": []}\n```\n\n\
            Final answer:\n```json\n{\n  \"verdict\": \"fix\",\n  \"summary\": \"Two small bugs\",\n  \"reasons\": [\"Fix null check\", \"Add test\"],\n  \"checks\": [{\"name\": \"cargo test\", \"ok\": false, \"note\": \"1 failed\"}]\n}\n```";
        let v = parse_verdict(text);
        assert_eq!(v.verdict, "fix");
        assert_eq!(v.summary, "Two small bugs");
        assert_eq!(v.reasons, vec!["Fix null check", "Add test"]);
        assert_eq!(v.checks, vec![VerdictCheck { name: "cargo test".into(), ok: false, note: "1 failed".into() }]);

        // An unclosed final block overrides an earlier block (valid or truncated).
        let unclosed_truncated = "```json\n{\"verdict\": \"ship\", \"summary\": \"example\", \"reasons\": []}\n```\n\n```json\n{\"verdict\": \"fix\", \"summary\": \"cut off";
        assert_eq!(parse_verdict(unclosed_truncated).verdict, "unknown");
        let unclosed_valid = "```json\n{\"verdict\": \"ship\", \"summary\": \"old\", \"reasons\": []}\n```\n\n```json\n{\"verdict\": \"fix\", \"summary\": \"real\", \"reasons\": [\"one\"]}";
        assert_eq!(parse_verdict(unclosed_valid).verdict, "fix");

        // Each valid verdict works, checks optional.
        for kind in ["ship", "fix", "start_over"] {
            let s = format!("```json\n{{\"verdict\": \"{kind}\", \"summary\": \"ok\", \"reasons\": []}}\n```");
            assert_eq!(parse_verdict(&s).verdict, kind);
        }

        // Bad JSON, missing block, unknown verdict -> unknown with first 300 chars.
        let missing = "Looks good to me overall.";
        let v = parse_verdict(missing);
        assert_eq!(v.verdict, "unknown");
        assert_eq!(v.summary, missing);

        let bad_json = "```json\n{not json}\n```";
        assert_eq!(parse_verdict(bad_json).verdict, "unknown");

        let unknown_val = "```json\n{\"verdict\": \"maybe\", \"summary\": \"hmm\", \"reasons\": []}\n```";
        assert_eq!(parse_verdict(unknown_val).verdict, "unknown");

        // Long text for unknown is cut to 300 chars.
        let long_plain = "a".repeat(500);
        let v = parse_verdict(&long_plain);
        assert_eq!(v.verdict, "unknown");
        assert_eq!(v.summary.chars().count(), 300);

        // Reasons and summary are cut; reasons capped at 20.
        let many_reasons: Vec<String> = (0..25).map(|i| format!("{i}:{}", "r".repeat(600))).collect();
        let long_summary = "s".repeat(1500);
        let block = json!({
            "verdict": "fix",
            "summary": long_summary,
            "reasons": many_reasons,
        });
        let v = parse_verdict(&format!("```json\n{block}\n```"));
        assert_eq!(v.verdict, "fix");
        assert_eq!(v.summary.chars().count(), 1000);
        assert_eq!(v.reasons.len(), 20);
        assert!(v.reasons.iter().all(|r| r.chars().count() == 500));
    }
}
