//! Model benchmarks (Replay & Compare) and redacted JSONL trajectory export.
//!
//! A benchmark replays a finished work run against 1–6 `(agent, model, effort)`
//! candidates, each starting in its own worktree from the source run's `before`
//! git snapshot and reviewed automatically by a cross-model reviewer.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sidefleet_core::{redact, Agent, Run, RunEvent, RunStatus, AGENTS, PERMISSION_MODES};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::auth::Caller;
use crate::db;
use crate::review::{self, ReviewSetting};
use crate::usage::ModelRate;
use crate::AppState;

const MAX_TARGETS: usize = 6;
const DEFAULT_BENCHMARKS_LIMIT: i64 = 50;
const MAX_BENCHMARKS_LIMIT: i64 = 200;
const DEFAULT_EXPORT_LIMIT: i64 = 100;
const MAX_EXPORT_LIMIT: i64 = 500;

pub(crate) struct ApiError(pub(crate) StatusCode, pub(crate) String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "benchmarks database error");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "database error".into())
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/runs/{id}/replay", post(replay_run))
        .route("/v1/benchmarks", get(list_benchmarks).post(create_benchmark))
        .route("/v1/benchmarks/{id}", get(get_benchmark).delete(delete_benchmark))
        .route("/v1/export/trajectories", get(export_trajectories))
}

#[derive(Debug, Deserialize)]
pub struct ReplayTarget {
    pub agent: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ReplayRequest {
    pub targets: Vec<ReplayTarget>,
    #[serde(default)]
    pub reviewer: Option<Value>,
    #[serde(default)]
    pub worker_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateBenchmarkRequest {
    pub repo: String,
    pub task: String,
    pub targets: Vec<ReplayTarget>,
    #[serde(default)]
    pub reviewer: Option<Value>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkEntry {
    pub run_id: Uuid,
    pub is_baseline: bool,
    pub position: i32,
    pub agent: Agent,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub status: RunStatus,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_run_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_status: Option<RunStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_agent: Option<Agent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_model: Option<String>,
    /// The reviewer wasn't told who did the work.
    #[serde(default)]
    pub review_blind: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Value>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub diff_files: i64,
    pub diff_added: i64,
    pub diff_removed: i64,
    pub used_snapshot: bool,
    /// Whether this entry's review came from the benchmark's judge. Absent when
    /// the benchmark has no fixed judge or the entry has no review yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_matches: Option<bool>,
    /// The reviewer was the same agent and model that did the work.
    #[serde(default)]
    pub self_judged: bool,
    /// Whether this entry started from the same files as the baseline. Absent
    /// when that isn't known (runs from workers that don't report it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_start: Option<bool>,
}

/// The one reviewer that judges every entry in a benchmark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judge {
    pub agent: Agent,
    /// Empty means the agent's default model.
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkDetail {
    pub id: Uuid,
    pub source_run_id: Uuid,
    pub repo: String,
    pub task: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<Value>,
    /// The fixed judge, for benchmarks made since judges were fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge: Option<Judge>,
    /// True when the finished reviews came from more than one agent or model, so
    /// their verdicts don't compare directly.
    #[serde(default)]
    pub judges_differ: bool,
    /// The batch it was started in, when several tasks were replayed at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    /// How many tasks that batch has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_size: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub entries: Vec<BenchmarkEntry>,
}

#[derive(Debug, Deserialize)]
struct ListBenchmarksQuery {
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    benchmark_id: Option<Uuid>,
    #[serde(default)]
    run_id: Option<Uuid>,
    #[serde(default)]
    verdict: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedTarget {
    pub(crate) agent: Agent,
    pub(crate) model: String,
    pub(crate) effort: Option<String>,
}

/// One candidate of a replay: the model, the machine it is pinned to and the snapshot it starts from.
pub(crate) struct PlannedRun {
    target: ParsedTarget,
    pub(crate) pinned: Option<String>,
    commit: Option<String>,
}

/// Goes ahead of the task in every replay. The original may have pushed or opened a pull
/// request; a replay that did the same would leave duplicates behind.
const REPLAY_NOTE: &str = "This is a replay of a past task, run to compare coding agents. Make the change in the working directory \
and run whatever checks you need, but do not push, open or merge pull requests, publish, deploy, message anyone or change \
anything outside this directory, even if the task asks for it: that already happened the first time.\n\nThe task:";

/// Turn the requested reviewer into the one judge every entry gets. An explicit
/// agent or "off" is kept. "auto" becomes a fixed agent from [`review::choose_judge`],
/// checked against the machines the entries are pinned to, or the caller's online
/// machines for any entry that isn't pinned.
pub(crate) async fn resolve_judge(
    state: &AppState,
    caller: &Caller,
    requested: ReviewSetting,
    entry_agents: &[Agent],
    pins: &[Option<String>],
) -> sqlx::Result<ReviewSetting> {
    if !matches!(requested, ReviewSetting::Auto) {
        return Ok(requested);
    }
    let org = caller.org_id();
    let mut machines: Vec<String> = pins.iter().flatten().cloned().collect();
    if pins.iter().any(Option::is_none) || pins.is_empty() {
        for w in db::list_workers(&state.pool, org).await? {
            if db::is_online(w.last_heartbeat_at) && db::worker_owner(&state.pool, org, &w.id).await? == caller.user_id() {
                machines.push(w.id);
            }
        }
    }
    machines.sort();
    machines.dedup();
    let mut runnable = Vec::with_capacity(machines.len());
    for m in &machines {
        if let Some((_, caps)) = review::worker_info(&state.pool, org, m).await? {
            runnable.push(review::runnable_reviewers(&state.pool, org, m, &caps).await?.0);
        }
    }
    let agent = review::choose_judge(entry_agents, &runnable);
    Ok(ReviewSetting::Agent { agent, model: db::default_model(agent).to_string(), effort: None })
}

pub(crate) fn parse_targets(raw: &[ReplayTarget]) -> Result<Vec<ParsedTarget>, ApiError> {
    if raw.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "pick at least one model to compare".into()));
    }
    if raw.len() > MAX_TARGETS {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("compare at most {MAX_TARGETS} models at a time"),
        ));
    }
    let mut out = Vec::with_capacity(raw.len());
    for t in raw {
        let agent = Agent::parse(t.agent.trim()).ok_or_else(|| {
            let all: Vec<&str> = AGENTS.iter().map(Agent::as_str).collect();
            ApiError(StatusCode::BAD_REQUEST, format!("agent must be one of {}", all.join(", ")))
        })?;
        let model = t.model.trim();
        agent.check_model(model).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
        let effort = match t.effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(e) => {
                agent.check_effort(e).map_err(|err| ApiError(StatusCode::BAD_REQUEST, err))?;
                Some(e.to_string())
            }
            None => None,
        };
        out.push(ParsedTarget { agent, model: model.to_string(), effort });
    }
    Ok(out)
}

async fn replay_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<ReplayRequest>,
) -> Result<(StatusCode, Json<BenchmarkDetail>), ApiError> {
    let targets = parse_targets(&req.targets)?;
    let reviewer = match &req.reviewer {
        None => ReviewSetting::Auto,
        Some(v) => review::parse_setting(v).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?,
    };

    let org = caller.org_id();
    let Some(source) = db::get_run(&state.pool, org, id).await? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "run not found".into()));
    };
    check_source(&caller, &source)?;

    let explicit_worker = req.worker_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(w) = explicit_worker {
        if db::worker_owner(&state.pool, org, w).await? != caller.user_id() {
            return Err(ApiError(StatusCode::FORBIDDEN, "that machine belongs to another user".into()));
        }
        for t in &targets {
            if !db::worker_has_agent(&state.pool, org, w, t.agent).await? {
                return Err(ApiError(
                    StatusCode::BAD_REQUEST,
                    format!("{w} doesn't have {}; pick an agent installed there, or leave the machine unpinned", t.agent.as_str()),
                ));
            }
        }
    }

    let plan = plan_replay(&state, &caller, &source, &targets, explicit_worker).await?;
    let entry_agents: Vec<Agent> = std::iter::once(source.agent).chain(targets.iter().map(|t| t.agent)).collect();
    let pins: Vec<Option<String>> = plan.iter().map(|p| p.pinned.clone()).collect();
    let judge = resolve_judge(&state, &caller, reviewer, &entry_agents, &pins).await?;

    let mut tx = state.pool.begin().await?;
    let (benchmark_id, queued_events) = insert_replay(&mut tx, &caller, &source, &plan, &judge, None).await?;
    tx.commit().await?;
    for ev in queued_events {
        state.events.publish(ev);
    }
    judge_original(&state, &caller, &source, &judge, None).await;

    let detail = load_benchmark(&state, org, benchmark_id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "benchmark not found after create".into()))?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// Whether `source` is finished work the caller may replay.
pub(crate) fn check_source(caller: &Caller, source: &Run) -> Result<(), ApiError> {
    if source.kind != "agent" || source.review_of.is_some() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "only coding tasks can be replayed for comparison".into(),
        ));
    }
    if !source.status.is_terminal() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "this task is still running; compare models once it finishes".into(),
        ));
    }
    if source.permission_mode.as_deref() == Some("bypassPermissions") && !caller.is_full() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "this API token's scope does not allow full-access runs".into(),
        ));
    }
    Ok(())
}

/// Where each target runs and what it starts from: the machine that has the source's
/// snapshot when it can run the target's agent, else any machine, from HEAD.
pub(crate) async fn plan_replay(
    state: &AppState,
    caller: &Caller,
    source: &Run,
    targets: &[ParsedTarget],
    explicit_worker: Option<&str>,
) -> sqlx::Result<Vec<PlannedRun>> {
    let org = caller.org_id();
    let before_commit = db::snapshot_commit(&state.pool, source.id, "before").await?;
    let files_on = match source.worker_id.as_deref().filter(|_| before_commit.is_some()) {
        Some(w) if db::worker_owner(&state.pool, org, w).await? == caller.user_id() => Some(w),
        _ => None,
    };
    let mut plan = Vec::with_capacity(targets.len());
    for t in targets {
        let pinned = match (explicit_worker, files_on) {
            (Some(w), _) => Some(w),
            (None, Some(fw)) if db::worker_has_agent(&state.pool, org, fw, t.agent).await? => Some(fw),
            _ => None,
        };
        let commit = before_commit.clone().filter(|_| pinned.is_some() && pinned == files_on);
        plan.push(PlannedRun { target: t.clone(), pinned: pinned.map(str::to_string), commit });
    }
    Ok(plan)
}

/// Record the benchmark with `source` as its baseline and queue its candidates. Publish the
/// returned events once the transaction commits.
pub(crate) async fn insert_replay(
    tx: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    source: &Run,
    plan: &[PlannedRun],
    judge: &ReviewSetting,
    batch_id: Option<Uuid>,
) -> sqlx::Result<(Uuid, Vec<RunEvent>)> {
    let org = caller.org_id();
    let stored_reviewer = judge.to_stored();
    let benchmark_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO benchmarks (id, org_id, source_run_id, repo, task, title, reviewer, created_by, batch_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(benchmark_id)
    .bind(org)
    .bind(source.id)
    .bind(&source.repo)
    .bind(&source.task)
    .bind(&source.title)
    .bind(&stored_reviewer)
    .bind(caller.user_id())
    .bind(batch_id)
    .execute(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO benchmark_runs (benchmark_id, run_id, is_baseline, position) VALUES ($1, $2, true, 0)")
        .bind(benchmark_id)
        .bind(source.id)
        .execute(&mut **tx)
        .await?;

    let mut events = Vec::with_capacity(plan.len());
    for (idx, p) in plan.iter().enumerate() {
        let run_id = Uuid::new_v4();
        let mode = replay_mode(source.permission_mode.as_deref(), batch_id.is_some(), p.target.agent);
        sqlx::query(
            "INSERT INTO runs (id, task, title, model, repo, status, permission_mode, isolation, pinned_worker_id, agent, forked_from, fork_commit, org_id, effort, created_by, review, context, batch_id)
             VALUES ($1, $2, $3, $4, $5, 'queued', $6, 'worktree', $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
        )
        .bind(run_id)
        .bind(&source.task)
        .bind(&source.title)
        .bind(&p.target.model)
        .bind(&source.repo)
        .bind(mode)
        .bind(&p.pinned)
        .bind(p.target.agent.as_str())
        .bind(source.id)
        .bind(&p.commit)
        .bind(org)
        .bind(&p.target.effort)
        .bind(caller.user_id())
        .bind(&stored_reviewer)
        .bind(REPLAY_NOTE)
        .bind(batch_id)
        .execute(&mut **tx)
        .await?;
        sqlx::query("INSERT INTO benchmark_runs (benchmark_id, run_id, is_baseline, position) VALUES ($1, $2, false, $3)")
            .bind(benchmark_id)
            .bind(run_id)
            .bind((idx + 1) as i32)
            .execute(&mut **tx)
            .await?;
        let payload = json!({
            "status": "queued",
            "task": source.task,
            "benchmark_id": benchmark_id,
            "forked_from": source.id,
        });
        events.push(db::append_event_locked(tx, run_id, "status", &payload).await?);
    }
    Ok((benchmark_id, events))
}

/// Have the judge review the original too, so "as good as the original" compares two
/// verdicts instead of one verdict and a guess. The benchmark stands without it, so
/// anything in the way is logged and the page offers "Review baseline" instead.
pub(crate) async fn judge_original(state: &AppState, caller: &Caller, source: &Run, judge: &ReviewSetting, batch_id: Option<Uuid>) {
    match judge_original_inner(state, caller, source, judge, batch_id).await {
        Ok(None) => tracing::info!(run_id = %source.id, "the benchmark's original was reviewed or queued for review"),
        Ok(Some(why)) => tracing::info!(run_id = %source.id, why, "the benchmark's original was not reviewed"),
        Err(e) => tracing::warn!(run_id = %source.id, error = %e, "queueing the original's review failed"),
    }
}

/// Queues the review. Returns why not when it can't be done fairly.
async fn judge_original_inner(
    state: &AppState,
    caller: &Caller,
    source: &Run,
    judge: &ReviewSetting,
    batch_id: Option<Uuid>,
) -> sqlx::Result<Option<&'static str>> {
    let ReviewSetting::Agent { agent, model, effort } = judge else { return Ok(Some("no fixed judge")) };
    let want = Judge { agent: *agent, model: model.clone(), effort: effort.clone() };
    let org = caller.org_id();
    if source.status != RunStatus::Succeeded || source.parent_id.is_some() || source.isolation != "worktree" || source.created_by != caller.user_id() {
        return Ok(Some("not the caller's own finished worktree task"));
    }
    let Some(worker_id) = source.worker_id.as_deref() else { return Ok(Some("no machine ran it")) };
    let Some((machine_name, caps)) = review::worker_info(&state.pool, org, worker_id).await? else {
        return Ok(Some("its machine is gone"));
    };
    let (available, _, _) = review::runnable_reviewers(&state.pool, org, worker_id, &caps).await?;
    let review::PickOutcome::Picked(picked) = review::pick_judge(source.agent, judge, None, &available) else {
        return Ok(Some("its machine can't run the judge"));
    };
    if picked.fell_back || !judge_is(&want, picked.agent, &picked.model, picked.effort.as_deref()) {
        return Ok(Some("its machine can't run the judge"));
    }

    let mut tx = state.pool.begin().await?;
    let Some(root) = db::lock_run(&mut tx, Some(org), source.id).await? else { return Ok(Some("it is gone")) };
    if root.archived_at.is_some() {
        return Ok(Some("it is archived"));
    }
    if let Some(batch) = batch_id {
        if !crate::benchmark_batches::still_wanted(&mut tx, batch).await? {
            return Ok(Some("its batch was stopped"));
        }
    }
    let thread = db::thread_runs_tx(&mut tx, org, root.id).await?;
    // Another review is fine: this one waits behind it.
    if thread.iter().any(|r| !r.status.is_terminal() && r.review_of.is_none()) {
        return Ok(Some("its thread is busy"));
    }
    // A later message changed the files the review would run its checks on.
    if thread.iter().any(|r| r.id != root.id && r.review_of.is_none() && matches!(r.kind.as_str(), "agent" | "restore" | "integrate")) {
        return Ok(Some("the task had more messages"));
    }
    let reviews: Vec<&Run> = thread.iter().filter(|r| r.review_of.is_some()).collect();
    // This judge's verdict stands if it was a blind one. An ordinary review knew who did the work.
    let blind: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM runs WHERE review_of = $1 AND org_id = $2 AND blind")
        .bind(root.id)
        .bind(org)
        .fetch_all(&mut *tx)
        .await?;
    // (Not one still under way for another batch: that batch can be stopped.)
    if reviews.iter().any(|r| r.status == RunStatus::Succeeded && blind.contains(&r.id) && judge_is(&want, r.agent, &r.model, r.effort.as_deref())) {
        return Ok(None);
    }
    if reviews.len() >= review::MAX_REVIEWS {
        return Ok(Some("it was reviewed too many times already"));
    }
    let started = review::start_review_tx(
        &mut tx,
        org,
        review::StartReview {
            work_messages: review::work_messages(&thread),
            work_run: root.clone(),
            reviewer: picked,
            permission_mode: replay_mode(root.permission_mode.as_deref(), batch_id.is_some(), *agent).map(str::to_string),
            created_by: caller.user_id(),
            machine_name,
            base_ref: None,
            focus: None,
            blind: true,
            batch_id,
        },
    )
    .await?;
    let review::StartOutcome::Started(_, events) = started else { return Ok(Some("the review could not be queued")) };
    tx.commit().await?;
    for ev in events {
        state.events.publish(ev);
    }
    Ok(None)
}

async fn create_benchmark(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(req): Json<CreateBenchmarkRequest>,
) -> Result<(StatusCode, Json<BenchmarkDetail>), ApiError> {
    let repo = req.repo.trim();
    if repo.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "repo must not be empty".into()));
    }
    let task = req.task.trim();
    if task.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "task must not be empty".into()));
    }
    if task.len() > crate::routes::MAX_TASK_BYTES {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("task is too long (limit is {} bytes)", crate::routes::MAX_TASK_BYTES),
        ));
    }
    if req.targets.len() < 2 {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "pick at least 2 models to compare on a new task".into(),
        ));
    }
    let targets = parse_targets(&req.targets)?;

    let permission_mode = match req.permission_mode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => {
            if !PERMISSION_MODES.contains(&m) {
                return Err(ApiError(
                    StatusCode::BAD_REQUEST,
                    format!("permission_mode must be one of {}", PERMISSION_MODES.join(", ")),
                ));
            }
            Some(m)
        }
        None => None,
    };
    if permission_mode == Some("bypassPermissions") && !caller.is_full() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "this API token's scope does not allow full-access runs".into(),
        ));
    }

    let reviewer = match &req.reviewer {
        None => ReviewSetting::Auto,
        Some(v) => review::parse_setting(v).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?,
    };

    let org = caller.org_id();
    let explicit_worker = req.worker_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(w) = explicit_worker {
        if db::worker_owner(&state.pool, org, w).await? != caller.user_id() {
            return Err(ApiError(StatusCode::FORBIDDEN, "that machine belongs to another user".into()));
        }
        for t in &targets {
            if !db::worker_has_agent(&state.pool, org, w, t.agent).await? {
                return Err(ApiError(
                    StatusCode::BAD_REQUEST,
                    format!("{w} doesn't have {}; pick an agent installed there, or leave the machine unpinned", t.agent.as_str()),
                ));
            }
        }
    }

    let entry_agents: Vec<Agent> = targets.iter().map(|t| t.agent).collect();
    let pins = vec![explicit_worker.map(str::to_string); targets.len()];
    let stored_reviewer = resolve_judge(&state, &caller, reviewer, &entry_agents, &pins).await?.to_stored();

    let benchmark_id = Uuid::new_v4();
    let run_ids: Vec<Uuid> = (0..targets.len()).map(|_| Uuid::new_v4()).collect();
    let baseline_run_id = run_ids[0];
    let pinned = explicit_worker.map(str::to_string);

    let mut tx = state.pool.begin().await?;
    let mut queued_events = Vec::with_capacity(targets.len());

    for (idx, (t, run_id)) in targets.iter().zip(run_ids.iter().copied()).enumerate() {
        let mode = permission_mode.map(|m| {
            if m == sidefleet_core::ASK_MODE && t.agent != Agent::Claude {
                "acceptEdits"
            } else {
                m
            }
        });
        sqlx::query(
            "INSERT INTO runs (id, task, model, repo, status, permission_mode, isolation, pinned_worker_id, agent, org_id, effort, created_by, review)
             VALUES ($1, $2, $3, $4, 'queued', $5, 'worktree', $6, $7, $8, $9, $10, $11)",
        )
        .bind(run_id)
        .bind(task)
        .bind(&t.model)
        .bind(repo)
        .bind(mode)
        .bind(&pinned)
        .bind(t.agent.as_str())
        .bind(org)
        .bind(&t.effort)
        .bind(caller.user_id())
        .bind(&stored_reviewer)
        .execute(&mut *tx)
        .await?;

        if idx == 0 {
            sqlx::query(
                "INSERT INTO benchmarks (id, org_id, source_run_id, repo, task, reviewer, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(benchmark_id)
            .bind(org)
            .bind(baseline_run_id)
            .bind(repo)
            .bind(task)
            .bind(&stored_reviewer)
            .bind(caller.user_id())
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "INSERT INTO benchmark_runs (benchmark_id, run_id, is_baseline, position)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(benchmark_id)
        .bind(run_id)
        .bind(idx == 0)
        .bind(idx as i32)
        .execute(&mut *tx)
        .await?;

        let ev = db::append_event_locked(
            &mut tx,
            run_id,
            "status",
            &json!({
                "status": "queued",
                "task": task,
                "benchmark_id": benchmark_id,
            }),
        )
        .await?;
        queued_events.push(ev);
    }

    tx.commit().await?;

    for ev in queued_events {
        state.events.publish(ev);
    }

    let detail = load_benchmark(&state, org, benchmark_id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "benchmark not found after create".into()))?;
    Ok((StatusCode::CREATED, Json(detail)))
}

async fn list_benchmarks(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<ListBenchmarksQuery>,
) -> Result<Json<Vec<BenchmarkDetail>>, ApiError> {
    let org = caller.org_id();
    let limit = q.limit.unwrap_or(DEFAULT_BENCHMARKS_LIMIT).clamp(1, MAX_BENCHMARKS_LIMIT);
    let repo = q.repo.as_deref().map(str::trim).filter(|s| !s.is_empty());

    // A batch the limit cuts through comes whole, or its card would miss tasks that still run.
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "WITH latest AS (SELECT id, batch_id FROM benchmarks
                          WHERE org_id = $1 AND ($2::text IS NULL OR repo = $2) ORDER BY created_at DESC, id LIMIT $3)
         SELECT id FROM benchmarks
          WHERE org_id = $1 AND ($2::text IS NULL OR repo = $2)
            AND (id IN (SELECT id FROM latest) OR batch_id IN (SELECT batch_id FROM latest WHERE batch_id IS NOT NULL))
          ORDER BY created_at DESC, id",
    )
    .bind(org)
    .bind(repo)
    .bind(limit)
    .fetch_all(&state.pool)
    .await?;

    let overrides = load_price_overrides(&state.pool, org).await?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(b) = load_benchmark_with_overrides(&state, org, id, &overrides).await? {
            out.push(b);
        }
    }
    Ok(Json(out))
}

async fn get_benchmark(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<BenchmarkDetail>, ApiError> {
    let Some(detail) = load_benchmark(&state, caller.org_id(), id).await? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "benchmark not found".into()));
    };
    Ok(Json(detail))
}

async fn delete_benchmark(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let batch: Option<Option<Uuid>> = sqlx::query_scalar("SELECT batch_id FROM benchmarks WHERE id = $1 AND org_id = $2")
        .bind(id)
        .bind(caller.org_id())
        .fetch_optional(&state.pool)
        .await?;
    if batch.flatten().is_some() {
        return Err(ApiError(StatusCode::CONFLICT, "this task is part of a batch replay; remove the whole batch instead".into()));
    }
    let res = sqlx::query("DELETE FROM benchmarks WHERE id = $1 AND org_id = $2")
        .bind(id)
        .bind(caller.org_id())
        .execute(&state.pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "benchmark not found".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn load_price_overrides(pool: &PgPool, org: Uuid) -> sqlx::Result<HashMap<String, ModelRate>> {
    let rows = sqlx::query(
        "SELECT model, input_per_m, output_per_m, cache_read_m, cache_write_m
         FROM usage_price_overrides WHERE org_id = $1",
    )
    .bind(org)
    .fetch_all(pool)
    .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for r in rows {
        let model: String = r.get("model");
        let input_per_m: f64 = r.get("input_per_m");
        let output_per_m: f64 = r.get("output_per_m");
        let cache_read_m: Option<f64> = r.get("cache_read_m");
        let cache_write_m: Option<f64> = r.get("cache_write_m");
        map.insert(
            model,
            ModelRate {
                input_per_m,
                output_per_m,
                cache_read_m: cache_read_m.unwrap_or(input_per_m * 0.1),
                cache_write_m: cache_write_m.unwrap_or(input_per_m * 1.25),
            },
        );
    }
    Ok(map)
}

async fn load_benchmark(state: &AppState, org: Uuid, id: Uuid) -> sqlx::Result<Option<BenchmarkDetail>> {
    let overrides = load_price_overrides(&state.pool, org).await?;
    load_benchmark_with_overrides(state, org, id, &overrides).await
}

pub(crate) async fn load_benchmark_with_overrides(
    state: &AppState,
    org: Uuid,
    id: Uuid,
    overrides: &HashMap<String, ModelRate>,
) -> sqlx::Result<Option<BenchmarkDetail>> {
    let Some(b) = sqlx::query(
        "SELECT id, source_run_id, repo, task, title, reviewer, created_at, batch_id,
                CASE WHEN b.batch_id IS NOT NULL
                     THEN (SELECT count(*) FROM benchmarks o WHERE o.batch_id = b.batch_id AND o.org_id = b.org_id) END AS batch_size
         FROM benchmarks b WHERE id = $1 AND org_id = $2",
    )
    .bind(id)
    .bind(org)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(None);
    };

    let run_rows = sqlx::query(
        "SELECT br.run_id, br.is_baseline, br.position,
                r.agent, r.model, r.effort, r.status, r.created_at, r.started_at, r.finished_at, r.fork_commit,
                r.forked_from
         FROM benchmark_runs br
         JOIN runs r ON r.id = br.run_id
         WHERE br.benchmark_id = $1 AND r.org_id = $2
         ORDER BY br.position ASC, r.created_at ASC",
    )
    .bind(id)
    .bind(org)
    .fetch_all(&state.pool)
    .await?;

    let judge = match ReviewSetting::from_stored(b.get::<Option<Value>, _>("reviewer").as_ref()) {
        ReviewSetting::Agent { agent, model, effort } => Some(Judge { agent, model, effort }),
        _ => None,
    };
    let judge_agent = judge.as_ref().map(|j| j.agent.as_str());
    let judge_model = judge.as_ref().map(|j| if j.model.is_empty() { db::default_model(j.agent) } else { j.model.as_str() });

    let mut entries = Vec::with_capacity(run_rows.len());
    // Per entry: the tree it started from, whether it's a replay fork, and whether the fork had a snapshot.
    let mut starts: Vec<(Option<String>, bool, bool)> = Vec::with_capacity(run_rows.len());
    let mut review_efforts: Vec<Option<String>> = Vec::new();
    for rr in run_rows {
        let run_id: Uuid = rr.get("run_id");
        let is_baseline: bool = rr.get("is_baseline");
        let position: i32 = rr.get("position");
        let agent_s: String = rr.get("agent");
        let agent = Agent::parse(&agent_s).unwrap_or(Agent::Claude);
        let model: String = rr.get("model");
        let effort: Option<String> = rr.get("effort");
        let status_s: String = rr.get("status");
        let status = RunStatus::parse(&status_s).unwrap_or(RunStatus::Queued);
        let created_at: DateTime<Utc> = rr.get("created_at");
        let started_at: Option<DateTime<Utc>> = rr.get("started_at");
        let finished_at: Option<DateTime<Utc>> = rr.get("finished_at");
        let fork_commit: Option<String> = rr.get("fork_commit");
        let forked_from: Option<Uuid> = rr.get("forked_from");
        let duration_ms = match (started_at, finished_at) {
            (Some(s), Some(f)) => Some((f - s).num_milliseconds().max(0)),
            _ => None,
        };

        // The judge's latest review of this work run, a blind one first, else anyone's.
        let review_row = sqlx::query(
            "SELECT id, status, agent, model, effort, verdict, blind
             FROM runs
             WHERE org_id = $1 AND review_of = $2
             ORDER BY COALESCE(blind AND agent = $3 AND model = $4 AND effort IS NOT DISTINCT FROM $5, false) DESC,
                      COALESCE(agent = $3 AND model = $4, false) DESC,
                      -- Another batch judging the same original again doesn't undo the verdict there is.
                      (blind AND status = 'succeeded') DESC, (blind AND status IN ('queued', 'running')) DESC,
                      created_at DESC LIMIT 1",
        )
        .bind(org)
        .bind(run_id)
        .bind(judge_agent)
        .bind(judge_model)
        .bind(judge.as_ref().and_then(|j| j.effort.as_deref()))
        .fetch_optional(&state.pool)
        .await?;

        let review_effort: Option<String> = review_row.as_ref().and_then(|rv| rv.get("effort"));
        let review_blind = review_row.as_ref().is_some_and(|rv| rv.get("blind"));
        let (review_run_id, review_status, review_agent, review_model, verdict) = match review_row {
            Some(rv) => {
                let rv_status: String = rv.get("status");
                let rv_agent: String = rv.get("agent");
                (
                    Some(rv.get("id")),
                    RunStatus::parse(&rv_status),
                    Agent::parse(&rv_agent),
                    Some(rv.get::<String, _>("model")),
                    rv.get::<Option<Value>, _>("verdict"),
                )
            }
            None => (None, None, None, None, None),
        };

        let (input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, cost_usd) =
            load_run_usage_totals(state, org, run_id, overrides).await?;

        let (diff_files, diff_added, diff_removed) = load_diff_stats(&state.pool, run_id).await?;

        entries.push(BenchmarkEntry {
            run_id,
            is_baseline,
            position,
            agent,
            model,
            effort,
            status,
            created_at,
            started_at,
            finished_at,
            duration_ms,
            review_run_id,
            review_status,
            review_agent,
            review_model,
            review_blind,
            verdict,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            reasoning_tokens,
            cost_usd,
            diff_files,
            diff_added,
            diff_removed,
            used_snapshot: is_baseline || fork_commit.is_some(),
            judge_matches: None,
            self_judged: false,
            same_start: None,
        });
        review_efforts.push(review_effort);
        starts.push((start_tree(&state.pool, run_id).await?, forked_from.is_some(), fork_commit.is_some()));
    }

    let base_tree = entries.iter().zip(&starts).find(|(e, _)| e.is_baseline).and_then(|(_, s)| s.0.clone());
    for ((e, effort), (tree, is_replay, forked)) in entries.iter_mut().zip(review_efforts).zip(starts) {
        e.same_start = same_start(e.is_baseline, base_tree.as_deref(), tree.as_deref(), is_replay, forked);
        if let (Some(ra), Some(rm)) = (e.review_agent, e.review_model.as_deref()) {
            let own = if e.model.is_empty() { db::default_model(e.agent) } else { e.model.as_str() };
            e.self_judged = ra == e.agent && rm == own;
            e.judge_matches = judge.as_ref().map(|j| judge_is(j, ra, rm, effort.as_deref()));
        }
    }
    let mut reviewers: Vec<(Agent, &str)> = entries
        .iter()
        .filter(|e| e.verdict.is_some())
        .filter_map(|e| Some((e.review_agent?, e.review_model.as_deref()?)))
        .collect();
    reviewers.sort_by(|a, b| (a.0.as_str(), a.1).cmp(&(b.0.as_str(), b.1)));
    reviewers.dedup();
    let judges_differ = reviewers.len() > 1;

    Ok(Some(BenchmarkDetail {
        id: b.get("id"),
        source_run_id: b.get("source_run_id"),
        repo: b.get("repo"),
        task: b.get("task"),
        title: b.get("title"),
        reviewer: b.get("reviewer"),
        judge,
        judges_differ,
        batch_id: b.get("batch_id"),
        batch_size: b.get("batch_size"),
        created_at: b.get("created_at"),
        entries,
    }))
}

/// Whether `model` from a review run is the judge's model (an empty judge model
/// means the agent's default).
fn judge_is(judge: &Judge, agent: Agent, model: &str, effort: Option<&str>) -> bool {
    let want = if judge.model.is_empty() { db::default_model(judge.agent) } else { judge.model.as_str() };
    let set = |e: Option<&str>| e.filter(|e| !e.is_empty()).map(str::to_string);
    judge.agent == agent && want == model && set(judge.effort.as_deref()) == set(effort)
}

/// The permission mode for `agent` to redo or judge a task made in `mode`. "Ask me" only works
/// with Claude Code, and nobody watches a batch to answer it. It lets the agent edit without
/// asking, so that is what the others get; plan mode couldn't change a file or run the checks.
fn replay_mode(mode: Option<&str>, batch: bool, agent: Agent) -> Option<&str> {
    mode.map(|m| if m == sidefleet_core::ASK_MODE && (batch || agent != Agent::Claude) { "acceptEdits" } else { m })
}

/// Whether an entry started from the baseline's files. Trees compare exactly when
/// both runs reported one. Without them, a replay fork that started from the
/// baseline's snapshot did, and one that started from HEAD may not have; a
/// new-task entry is unknown.
fn same_start(is_baseline: bool, base_tree: Option<&str>, tree: Option<&str>, is_replay: bool, forked: bool) -> Option<bool> {
    if is_baseline {
        return Some(true);
    }
    match (base_tree, tree) {
        (Some(a), Some(b)) => Some(a == b),
        _ if is_replay => Some(forked),
        _ => None,
    }
}

/// The tree a run's first turn started from, from its first `snapshot` event.
async fn start_tree(pool: &PgPool, run_id: Uuid) -> sqlx::Result<Option<String>> {
    let tree: Option<Option<String>> = sqlx::query_scalar(
        "SELECT payload->>'before_tree' FROM run_events WHERE run_id = $1 AND kind = 'snapshot' ORDER BY seq ASC LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(pool)
    .await?;
    Ok(tree.flatten().filter(|t| (40..=64).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_hexdigit())))
}

async fn load_run_usage_totals(
    state: &AppState,
    org: Uuid,
    run_id: Uuid,
    overrides: &HashMap<String, ModelRate>,
) -> sqlx::Result<(i64, i64, i64, i64, i64, Option<f64>)> {
    let rows = sqlx::query(
        "SELECT model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, cost_usd
         FROM run_usage
         WHERE org_id = $1 AND run_id = $2",
    )
    .bind(org)
    .bind(run_id)
    .fetch_all(&state.pool)
    .await?;

    let mut inp = 0i64;
    let mut out = 0i64;
    let mut cr = 0i64;
    let mut cw = 0i64;
    let mut reas = 0i64;
    let mut total_cost = 0.0f64;
    let mut has_cost = false;

    for r in rows {
        let model: String = r.get("model");
        let i: i64 = r.get("input_tokens");
        let o: i64 = r.get("output_tokens");
        let c_r: i64 = r.get("cache_read_tokens");
        let c_w: i64 = r.get("cache_write_tokens");
        let rs: i64 = r.get("reasoning_tokens");
        let direct: Option<f64> = r.get("cost_usd");
        inp += i;
        out += o;
        cr += c_r;
        cw += c_w;
        reas += rs;

        if let Some(c) = direct {
            total_cost += c;
            has_cost = true;
        } else if let Some(rate) = state.usage_rates.lookup(&model, overrides) {
            let est = (i as f64 * rate.input_per_m
                + (o + rs) as f64 * rate.output_per_m
                + c_r as f64 * rate.cache_read_m
                + c_w as f64 * rate.cache_write_m)
                / 1_000_000.0;
            total_cost += est;
            has_cost = true;
        }
    }

    Ok((inp, out, cr, cw, reas, has_cost.then_some(total_cost)))
}

async fn load_diff_stats(pool: &PgPool, run_id: Uuid) -> sqlx::Result<(i64, i64, i64)> {
    let row = sqlx::query(
        "SELECT payload FROM run_events
         WHERE run_id = $1 AND kind = 'diff'
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(pool)
    .await?;
    let Some(r) = row else {
        return Ok((0, 0, 0));
    };
    let payload: Value = r.get("payload");
    let d = payload
        .get("total")
        .filter(|t| !t.is_null())
        .or_else(|| payload.get("turn"))
        .unwrap_or(&payload);
    let files = d.get("file_count").and_then(Value::as_i64).unwrap_or(0);
    let added = d.get("additions").and_then(Value::as_i64).unwrap_or(0);
    let removed = d.get("deletions").and_then(Value::as_i64).unwrap_or(0);
    Ok((files, added, removed))
}

async fn load_diff_patch(pool: &PgPool, run_id: Uuid) -> sqlx::Result<Option<String>> {
    let row = sqlx::query(
        "SELECT payload FROM run_events
         WHERE run_id = $1 AND kind = 'diff'
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(pool)
    .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let payload: Value = r.get("payload");
    let d = payload
        .get("total")
        .filter(|t| !t.is_null())
        .or_else(|| payload.get("turn"))
        .unwrap_or(&payload);
    if let Some(p) = d.get("patch").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Ok(Some(redact(p)));
    }
    if let Some(files) = d.get("files").and_then(Value::as_array) {
        let mut combined = String::new();
        for f in files {
            if let Some(p) = f.get("patch").and_then(Value::as_str) {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(p);
            }
        }
        if !combined.is_empty() {
            return Ok(Some(redact(&combined)));
        }
    }
    Ok(None)
}

async fn export_trajectories(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<ExportQuery>,
) -> Result<Response, ApiError> {
    let org = caller.org_id();
    let format = q.format.as_deref().unwrap_or("trajectories").trim();
    if format != "trajectories" && format != "preferences" {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "format must be \"trajectories\" or \"preferences\"".into(),
        ));
    }
    let limit = q.limit.unwrap_or(DEFAULT_EXPORT_LIMIT).clamp(1, MAX_EXPORT_LIMIT);
    let overrides = load_price_overrides(&state.pool, org).await?;

    if format == "preferences" {
        let body = build_preferences_jsonl(&state, org, &q, limit, &overrides).await?;
        return Ok((
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8"),
                (header::CONTENT_DISPOSITION, "attachment; filename=\"sidefleet-preferences.jsonl\""),
            ],
            body,
        )
            .into_response());
    }

    let root_ids = select_export_roots(&state.pool, org, &q, limit).await?;
    let mut lines = Vec::new();
    for root_id in root_ids {
        if let Some(rec) = build_trajectory_record(&state, org, root_id, q.verdict.as_deref(), &overrides).await? {
            lines.push(serde_json::to_string(&rec).unwrap_or_default());
        }
    }
    let mut body = lines.join("\n");
    if !body.is_empty() {
        body.push('\n');
    }

    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"sidefleet-trajectories.jsonl\""),
        ],
        body,
    )
        .into_response())
}

async fn select_export_roots(pool: &PgPool, org: Uuid, q: &ExportQuery, limit: i64) -> sqlx::Result<Vec<Uuid>> {
    if let Some(run_id) = q.run_id {
        let Some(r) = db::get_run(pool, org, run_id).await? else {
            return Ok(vec![]);
        };
        return Ok(vec![r.parent_id.unwrap_or(r.id)]);
    }
    if let Some(bid) = q.benchmark_id {
        return sqlx::query_scalar(
            "SELECT br.run_id
             FROM benchmark_runs br
             JOIN benchmarks b ON b.id = br.benchmark_id
             JOIN runs r ON r.id = br.run_id
             WHERE b.id = $1 AND b.org_id = $2
               AND r.status IN ('succeeded', 'failed', 'stopped')
             ORDER BY br.position ASC
             LIMIT $3",
        )
        .bind(bid)
        .bind(org)
        .bind(limit)
        .fetch_all(pool)
        .await;
    }
    if let Some(repo) = q.repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return sqlx::query_scalar(
            "SELECT id FROM runs
             WHERE org_id = $1 AND parent_id IS NULL AND kind = 'agent' AND review_of IS NULL
               AND repo = $2 AND status IN ('succeeded', 'failed', 'stopped')
             ORDER BY created_at DESC LIMIT $3",
        )
        .bind(org)
        .bind(repo)
        .bind(limit)
        .fetch_all(pool)
        .await;
    }
    sqlx::query_scalar(
        "SELECT id FROM runs
         WHERE org_id = $1 AND parent_id IS NULL AND kind = 'agent' AND review_of IS NULL
           AND status IN ('succeeded', 'failed', 'stopped')
         ORDER BY created_at DESC LIMIT $2",
    )
    .bind(org)
    .bind(limit)
    .fetch_all(pool)
    .await
}

async fn build_trajectory_record(
    state: &AppState,
    org: Uuid,
    root_id: Uuid,
    verdict_filter: Option<&str>,
    overrides: &HashMap<String, ModelRate>,
) -> sqlx::Result<Option<Value>> {
    let runs = db::thread_runs(&state.pool, org, root_id).await?;
    let Some(root) = runs.first() else {
        return Ok(None);
    };
    let latest_review = runs.iter().rev().find(|r| r.review_of.is_some() && r.verdict.is_some());
    let verdict = latest_review.and_then(|r| r.verdict.clone());
    if let Some(vf) = verdict_filter.map(str::trim).filter(|s| !s.is_empty()) {
        let actual = verdict.as_ref().and_then(|v| v.get("verdict")).and_then(Value::as_str);
        if actual != Some(vf) {
            return Ok(None);
        }
    }

    let mut turns = Vec::new();
    let mut latest_diff: Option<String> = None;
    let mut total_in = 0i64;
    let mut total_out = 0i64;
    let mut total_cost = 0.0f64;
    let mut has_cost = false;

    for r in &runs {
        if r.kind != "agent" || r.review_of.is_some() {
            continue;
        }
        let (i, o, _, _, _, c) = load_run_usage_totals(state, org, r.id, overrides).await?;
        total_in += i;
        total_out += o;
        if let Some(cost) = c {
            total_cost += cost;
            has_cost = true;
        }
        if let Some(p) = load_diff_patch(&state.pool, r.id).await? {
            latest_diff = Some(p);
        }

        turns.push(json!({
            "role": "user",
            "text": redact(r.task.trim()),
        }));

        let events = db::events_since(&state.pool, r.id, 0).await?;
        let mut assistant_parts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<Value> = Vec::new();
        for ev in &events {
            match ev.kind.as_str() {
                "assistant_text" => {
                    if let Some(t) = ev.payload.get("text").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        assistant_parts.push(redact(t));
                    }
                }
                "tool_use" => {
                    let name = ev.payload.get("name").and_then(Value::as_str).unwrap_or("");
                    let summary = ev.payload.get("summary").and_then(Value::as_str).unwrap_or("");
                    tool_calls.push(json!({
                        "name": name,
                        "summary": redact(summary),
                    }));
                }
                "result" => {
                    if let Some(t) = ev.payload.get("result").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        let red = redact(t);
                        if assistant_parts.last().map(String::as_str) != Some(red.as_str()) {
                            assistant_parts.push(red);
                        }
                    }
                }
                _ => {}
            }
        }
        turns.push(json!({
            "role": "assistant",
            "agent": r.agent,
            "model": r.model,
            "text": assistant_parts.join("\n\n"),
            "tool_calls": tool_calls,
        }));
    }

    let duration_ms = match (root.started_at, root.finished_at) {
        (Some(s), Some(f)) => Some((f - s).num_milliseconds().max(0)),
        _ => None,
    };

    Ok(Some(json!({
        "schema": "sidefleet.trajectory.v1",
        "run_id": root.id,
        "thread_id": root.id,
        "repo": root.repo,
        "agent": root.agent,
        "model": root.model,
        "effort": root.effort,
        "status": root.status,
        "task": redact(&root.task),
        "title": root.title.as_deref().map(redact),
        "turns": turns,
        "diff": latest_diff,
        "verdict": verdict,
        "usage": {
            "input_tokens": total_in,
            "output_tokens": total_out,
            "cost_usd": has_cost.then_some(total_cost),
        },
        "duration_ms": duration_ms,
        "created_at": root.created_at,
    })))
}

fn entry_score(e: &BenchmarkEntry) -> i32 {
    if let Some(v) = e.verdict.as_ref().and_then(|v| v.get("verdict")).and_then(Value::as_str) {
        return match v {
            "ship" => 3,
            "fix" => 1,
            "start_over" => 0,
            _ => 1,
        };
    }
    match e.status {
        RunStatus::Succeeded => 2,
        RunStatus::Failed | RunStatus::Stopped => 0,
        _ => -1,
    }
}

async fn build_preferences_jsonl(
    state: &AppState,
    org: Uuid,
    q: &ExportQuery,
    limit: i64,
    overrides: &HashMap<String, ModelRate>,
) -> sqlx::Result<String> {
    let benchmark_ids: Vec<Uuid> = if let Some(bid) = q.benchmark_id {
        vec![bid]
    } else if let Some(repo) = q.repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query_scalar(
            "SELECT id FROM benchmarks WHERE org_id = $1 AND repo = $2 ORDER BY created_at DESC LIMIT $3",
        )
        .bind(org)
        .bind(repo)
        .bind(limit)
        .fetch_all(&state.pool)
        .await?
    } else {
        sqlx::query_scalar("SELECT id FROM benchmarks WHERE org_id = $1 ORDER BY created_at DESC LIMIT $2")
            .bind(org)
            .bind(limit)
            .fetch_all(&state.pool)
            .await?
    };

    let mut lines = Vec::new();
    for bid in benchmark_ids {
        let Some(b) = load_benchmark_with_overrides(state, org, bid, overrides).await? else {
            continue;
        };
        let finished: Vec<&BenchmarkEntry> = b.entries.iter().filter(|e| e.status.is_terminal()).collect();
        for chosen in &finished {
            let c_score = entry_score(chosen);
            if c_score < 2 {
                continue;
            }
            for rejected in &finished {
                if chosen.run_id == rejected.run_id {
                    continue;
                }
                if entry_score(rejected) >= c_score {
                    continue;
                }
                let Some(c_rec) = build_trajectory_record(state, org, chosen.run_id, None, overrides).await? else {
                    continue;
                };
                let Some(r_rec) = build_trajectory_record(state, org, rejected.run_id, None, overrides).await? else {
                    continue;
                };
                let pair = json!({
                    "schema": "sidefleet.preference.v1",
                    "benchmark_id": b.id,
                    "repo": b.repo,
                    "task": redact(&b.task),
                    "chosen": c_rec,
                    "rejected": r_rec,
                });
                lines.push(serde_json::to_string(&pair).unwrap_or_default());
                if lines.len() >= limit as usize {
                    break;
                }
            }
            if lines.len() >= limit as usize {
                break;
            }
        }
        if lines.len() >= limit as usize {
            break;
        }
    }

    let mut body = lines.join("\n");
    if !body.is_empty() {
        body.push('\n');
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_judge_is_an_agent_a_model_and_an_effort() {
        let judge = Judge { agent: Agent::Claude, model: String::new(), effort: Some("high".into()) };
        assert!(judge_is(&judge, Agent::Claude, "sonnet", Some("high")), "no model means the default one");
        assert!(!judge_is(&judge, Agent::Claude, "sonnet", Some("low")));
        assert!(!judge_is(&judge, Agent::Claude, "opus", Some("high")));
        let plain = Judge { effort: None, ..judge };
        assert!(judge_is(&plain, Agent::Claude, "sonnet", Some("")));
        assert!(!judge_is(&plain, Agent::Claude, "sonnet", Some("high")));
    }

    #[test]
    fn nobody_answers_ask_me_in_a_batch() {
        assert_eq!(replay_mode(Some("ask"), false, Agent::Claude), Some("ask"));
        assert_eq!(replay_mode(Some("ask"), true, Agent::Claude), Some("acceptEdits"));
        assert_eq!(replay_mode(Some("ask"), false, Agent::Codex), Some("acceptEdits"));
        assert_eq!(replay_mode(Some("bypassPermissions"), true, Agent::Codex), Some("bypassPermissions"));
        assert_eq!(replay_mode(None, true, Agent::Codex), None);
    }
}
