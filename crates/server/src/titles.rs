//! A thread's title: renamed by hand, or written again by its agent.
//!
//! A rename (`PUT /v1/runs/:id/title`) sets it at once. Writing it again
//! (`POST /v1/runs/:id/title/regenerate`) is a job for the thread's own machine: its worker picks
//! it up on its next claim or heartbeat, has the thread's agent name the thread from the messages
//! people sent in it, and reports back. The page polls `GET /v1/runs/:id/title/regenerate` until
//! the job is done. Jobs live in memory only: a restart forgets them, and the page says so.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sidefleet_core::{Agent, Run, TitleDone, TitleJob, MAX_TITLE_CHARS};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::{Caller, WorkerAuth};
use crate::db;
use crate::routes::{not_found, own_thread, ApiError};
use crate::AppState;

/// A job no machine finished is given up after this long. The agent itself gets a minute.
const LIMIT: Duration = Duration::from_secs(3 * 60);
/// Finished ones are forgotten after this long.
const KEEP: Duration = Duration::from_secs(10 * 60);
/// How many of the thread's messages the agent reads: the first and the latest ones.
const MAX_MESSAGES: usize = 10;
/// How much of each message it gets.
const MAX_MESSAGE_CHARS: usize = 4_000;

#[derive(Debug, Clone)]
struct Job {
    org: Uuid,
    root: Uuid,
    worker_id: String,
    started: Instant,
    taken: bool,
    /// `waiting`, `working`, `done` or `failed`.
    state: &'static str,
    job: TitleJob,
    title: Option<String>,
    message: Option<String>,
}

impl Job {
    fn finished(&self) -> bool {
        matches!(self.state, "done" | "failed")
    }

    fn end(&mut self, title: Option<String>, message: Option<String>) {
        self.state = if title.is_some() { "done" } else { "failed" };
        self.title = title;
        self.message = message;
    }

    fn view(&self) -> Value {
        json!({ "id": self.job.id, "state": self.state, "title": self.title, "message": self.message })
    }
}

/// Titles being written again, in memory only.
#[derive(Clone, Default)]
pub struct Retitles {
    inner: Arc<Mutex<HashMap<Uuid, Job>>>,
}

impl Retitles {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<Uuid, Job>) -> T) -> T {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for j in map.values_mut() {
            if !j.finished() && j.started.elapsed() > LIMIT {
                j.end(None, Some("The machine didn't answer in time.".into()));
            }
        }
        map.retain(|_, j| j.started.elapsed() < KEEP);
        f(&mut map)
    }

    /// Hand the worker `worker_id` its new jobs (in any of `orgs`), once.
    pub fn take_jobs(&self, orgs: &[Uuid], worker_id: &str) -> Vec<TitleJob> {
        self.with(|m| {
            m.values_mut()
                .filter(|j| !j.taken && !j.finished() && j.worker_id == worker_id && orgs.contains(&j.org))
                .map(|j| {
                    j.taken = true;
                    j.state = "working";
                    j.job.clone()
                })
                .collect()
        })
    }

    pub fn has_jobs(&self, orgs: &[Uuid], worker_id: &str) -> bool {
        self.with(|m| m.values().any(|j| !j.taken && !j.finished() && j.worker_id == worker_id && orgs.contains(&j.org)))
    }

    /// The latest job for the thread `root`.
    fn latest(&self, org: Uuid, root: Uuid) -> Option<Value> {
        self.with(|m| m.values().filter(|j| j.org == org && j.root == root).max_by_key(|j| j.started).map(Job::view))
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/runs/{id}/title", put(rename))
        .route("/v1/runs/{id}/title/regenerate", post(regenerate).get(status))
}

pub fn worker_router() -> Router<AppState> {
    Router::new().route("/v1/worker/titles/{id}", post(done))
}

/// A title someone typed: one line, spaces collapsed. None when nothing is left or it's too long.
pub fn typed_title(s: &str) -> Option<String> {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty() && line.chars().count() <= MAX_TITLE_CHARS).then_some(line)
}

#[derive(Deserialize)]
struct RenameBody {
    title: String,
}

/// Name a thread. Any run of it may be named; the root comes back. Like pinning, an org
/// owner may rename anyone's thread.
async fn rename(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(body): Json<RenameBody>) -> Result<Json<Run>, ApiError> {
    let Some(title) = typed_title(&body.title) else {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("a title is one line of 1 to {MAX_TITLE_CHARS} characters")));
    };
    if !caller.is_owner() {
        own_thread(&state, &caller, id).await?;
    }
    let root = db::set_title(&state.pool, caller.org_id(), id, &title).await?.ok_or_else(not_found)?;
    tracing::info!(run_id = %root.id, "thread renamed");
    Ok(Json(root))
}

/// The agent that names the thread: its latest one, else its first, if that agent writes titles.
fn writer(thread: &[Run]) -> Option<Agent> {
    let writes = |a: Agent| matches!(a, Agent::Claude | Agent::Codex);
    let latest = thread.iter().rev().find(|r| r.kind == "agent" && r.review_of.is_none()).map(|r| r.agent);
    latest.filter(|a| writes(*a)).or_else(|| thread.first().map(|r| r.agent).filter(|a| writes(*a)))
}

/// What the agent reads: the first message and the latest ones, each cut.
fn messages(thread: &[Run]) -> Vec<String> {
    let all: Vec<&Run> = thread.iter().filter(|r| r.kind == "agent" && r.review_of.is_none() && !r.task.trim().is_empty()).collect();
    let picked: Vec<&Run> = if all.len() <= MAX_MESSAGES {
        all
    } else {
        std::iter::once(all[0]).chain(all[all.len() - (MAX_MESSAGES - 1)..].iter().copied()).collect()
    };
    picked.iter().map(|r| r.task.trim().chars().take(MAX_MESSAGE_CHARS).collect()).collect()
}

/// Have the thread's agent write its title again, on the machine the thread runs on. Only
/// the thread's owner may: it runs on their machine. One job per thread at a time; asking
/// again while one is going returns that one.
async fn regenerate(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<(StatusCode, Json<Value>), ApiError> {
    let root = own_thread(&state, &caller, id).await?;
    let org = caller.org_id();
    if let Some(going) = state.retitles.with(|m| m.values().find(|j| j.org == org && j.root == root.id && !j.finished()).map(Job::view)) {
        return Ok((StatusCode::ACCEPTED, Json(going)));
    }
    let thread = db::thread_runs(&state.pool, org, root.id).await?;
    let Some(agent) = writer(&thread) else {
        return Err(ApiError(StatusCode::BAD_REQUEST, "only Claude Code and Codex write titles; rename the thread instead".into()));
    };
    let Some(worker_id) = thread.iter().rev().find_map(|r| r.worker_id.clone()) else {
        return Err(ApiError(StatusCode::CONFLICT, "this thread hasn't run on a machine yet".into()));
    };
    let row = sqlx::query("SELECT display_name, last_heartbeat_at, capabilities FROM workers WHERE org_id = $1 AND id = $2")
        .bind(org)
        .bind(&worker_id)
        .fetch_optional(&state.pool)
        .await?;
    let Some(row) = row else {
        return Err(ApiError(StatusCode::CONFLICT, "the machine this thread ran on is gone; rename it instead".into()));
    };
    let machine: String = row.get("display_name");
    let caps: Value = row.get("capabilities");
    if !db::is_online(row.get("last_heartbeat_at")) {
        return Err(ApiError(StatusCode::CONFLICT, format!("{machine} is offline; try again when it's back, or rename the thread")));
    }
    if caps["can_write_titles"].as_bool() != Some(true) {
        return Err(ApiError(StatusCode::CONFLICT, format!("Sidefleet on {machine} is too old to write titles; update it, or rename the thread")));
    }
    let job = Job {
        org,
        root: root.id,
        worker_id: worker_id.clone(),
        started: Instant::now(),
        taken: false,
        state: "waiting",
        job: TitleJob { id: Uuid::new_v4(), agent, messages: messages(&thread), previous: root.title.clone() },
        title: None,
        message: None,
    };
    let v = job.view();
    state.retitles.with(|m| m.insert(job.job.id, job));
    // Wake the machine's held claim, so it starts at once.
    state.claims.signal(org);
    tracing::info!(run_id = %root.id, worker = %worker_id, %agent, "title asked for");
    Ok((StatusCode::ACCEPTED, Json(v)))
}

/// How the latest job for the thread is going: `{id, state, title, message}`.
async fn status(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<Value>, ApiError> {
    let run = db::get_run(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    let root = run.parent_id.unwrap_or(run.id);
    state.retitles.latest(caller.org_id(), root).map(Json).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no title is being written for this thread".into()))
}

#[derive(Deserialize)]
struct WorkerQuery {
    worker_id: String,
}

/// The worker reports the title its agent wrote, which names the thread, or why there is none.
async fn done(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Query(q): Query<WorkerQuery>,
    Json(body): Json<TitleDone>,
) -> Result<StatusCode, ApiError> {
    // Only the orgs where it is this machine: a teammate can hold the same id in another.
    let auth = auth.for_machine(&state.pool, &q.worker_id).await?.ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "this token doesn't belong to that machine".into()))?;
    let Some(job) = state.retitles.with(|m| m.get(&id).filter(|j| j.worker_id == q.worker_id && auth.orgs.contains(&j.org) && !j.finished()).cloned()) else {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such title job".into()));
    };
    let title = body.title.as_deref().and_then(sidefleet_core::clean_title);
    let (title, message) = match title {
        Some(t) => match db::set_title(&state.pool, job.org, job.root, &t).await? {
            Some(_) => (Some(t), None),
            None => (None, Some("The thread is gone.".to_string())),
        },
        None => (None, Some(body.error.map(|e| sidefleet_core::redact(&e).chars().take(300).collect()).unwrap_or_else(|| "The agent wrote no title.".into()))),
    };
    match &title {
        Some(_) => tracing::info!(run_id = %job.root, "title written again"),
        None => tracing::warn!(run_id = %job.root, why = message.as_deref().unwrap_or(""), "no new title"),
    }
    state.retitles.with(|m| {
        if let Some(j) = m.get_mut(&id) {
            j.end(title, message);
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(task: &str, agent: &str, extra: Value) -> Run {
        let mut v = json!({
            "id": Uuid::new_v4(), "task": task, "agent": agent, "model": "default", "repo": "r", "status": "succeeded",
            "worker_id": null, "stop_requested": false, "created_at": "2026-01-01T00:00:00Z", "started_at": null, "finished_at": null, "result": null,
        });
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn typed_titles_are_one_line_and_not_too_long() {
        assert_eq!(typed_title("  Fix   the\nlogin loop ").as_deref(), Some("Fix the login loop"));
        assert_eq!(typed_title("\"Quoted.\"").as_deref(), Some("\"Quoted.\""), "what someone typed stays as typed");
        assert_eq!(typed_title(" \n "), None);
        assert!(typed_title(&"é".repeat(MAX_TITLE_CHARS)).is_some());
        assert_eq!(typed_title(&"é".repeat(MAX_TITLE_CHARS + 1)), None);
    }

    #[test]
    fn the_latest_agent_that_writes_titles_names_it() {
        let claude = run("a", "claude", json!({}));
        let codex = run("b", "codex", json!({}));
        let opencode = run("c", "opencode", json!({}));
        assert_eq!(writer(&[claude.clone(), codex.clone()]), Some(Agent::Codex));
        assert_eq!(writer(&[claude.clone(), opencode.clone()]), Some(Agent::Claude), "falls back to the first");
        assert_eq!(writer(&[opencode.clone(), claude.clone()]), Some(Agent::Claude));
        assert_eq!(writer(&[claude, opencode.clone()]), Some(Agent::Claude));
        assert_eq!(writer(&[opencode]), None, "may be a local model");
    }

    #[test]
    fn it_reads_the_first_message_and_the_latest_ones() {
        let mut thread: Vec<Run> = (0..15).map(|i| run(&format!("message {i}"), "claude", json!({}))).collect();
        thread.push(run("Open a pull request", "claude", json!({"kind": "pr"})));
        thread.push(run("Review it", "claude", json!({"review_of": Uuid::new_v4()})));
        let got = messages(&thread);
        assert_eq!(got.len(), MAX_MESSAGES);
        assert_eq!(got[0], "message 0");
        assert_eq!(got[1], "message 6");
        assert_eq!(got.last().unwrap(), "message 14");
        let long = run(&"x".repeat(MAX_MESSAGE_CHARS + 10), "claude", json!({}));
        assert_eq!(messages(&[long])[0].len(), MAX_MESSAGE_CHARS);
    }

    #[test]
    fn jobs_go_to_their_machine_once_and_give_up_in_time() {
        let r = Retitles::default();
        let org = Uuid::new_v4();
        let id = Uuid::new_v4();
        let job = |started| Job {
            org,
            root: Uuid::new_v4(),
            worker_id: "m1".into(),
            started,
            taken: false,
            state: "waiting",
            job: TitleJob { id, agent: Agent::Claude, messages: vec!["hi".into()], previous: None },
            title: None,
            message: None,
        };
        r.with(|m| m.insert(id, job(Instant::now())));
        assert!(!r.has_jobs(&[org], "m2"));
        assert!(!r.has_jobs(&[Uuid::new_v4()], "m1"), "another org's machine with the same id");
        assert!(r.has_jobs(&[org], "m1"));
        assert_eq!(r.take_jobs(&[org], "m1").len(), 1);
        assert!(r.take_jobs(&[org], "m1").is_empty(), "handed out once");
        let Some(old) = Instant::now().checked_sub(LIMIT + Duration::from_secs(1)) else { return };
        r.with(|m| m.insert(id, job(old)));
        assert_eq!(r.with(|m| m[&id].state), "failed");
    }
}
