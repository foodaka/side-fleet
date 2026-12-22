//! Replaying several past tasks at once ("replay my last 10 tasks"), with one combined
//! answer per model: how many of them it would have shipped, against the originals.
//!
//! A batch is a set of ordinary benchmarks ([`crate::benchmarks`]) with the same
//! `batch_id`, the same candidates in the same positions, and one judge.

use std::collections::HashSet;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sidefleet_core::{Agent, Capabilities, RunStatus};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::auth::Caller;
use crate::benchmarks::{self, ApiError, BenchmarkDetail, BenchmarkEntry, Judge, ReplayTarget};
use crate::db;
use crate::review::{self, ReviewSetting};
use crate::AppState;

const MAX_TASKS: usize = 10;
/// Each model runs every task, so a batch allows fewer than a single benchmark.
const MAX_TARGETS: usize = 3;
const MAX_REPLAYABLE: i64 = 30;
/// Fewer comparable tasks than this and the answer is an anecdote.
const MIN_PAIRED: usize = 5;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/benchmarks/replayable", get(list_replayable))
        .route("/v1/benchmarks/batches", post(create_batch))
        .route("/v1/benchmarks/batches/{id}", get(get_batch).delete(delete_batch))
        .route("/v1/benchmarks/batches/{id}/stop", post(stop_batch))
}

/// Whether a batch queued this run: a replay, its review, or the judge's review of an original.
pub(crate) async fn is_batch_run(pool: &PgPool, run_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT batch_id IS NOT NULL FROM runs WHERE id = $1").bind(run_id).fetch_one(pool).await
}

/// Whether the batch may still queue runs: false once someone stopped or removed it. Holds
/// off a stop until `tx` ends, so the stop sees whatever `tx` queued.
pub(crate) async fn still_wanted(tx: &mut Transaction<'_, Postgres>, batch: Uuid) -> sqlx::Result<bool> {
    let stopped: Option<bool> = sqlx::query_scalar("SELECT stopped_at IS NOT NULL FROM benchmarks WHERE batch_id = $1 ORDER BY id LIMIT 1 FOR SHARE")
        .bind(batch)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(stopped == Some(false))
}

/// A past task that can be replayed from exactly where it started.
#[derive(Debug, Serialize)]
struct ReplayableTask {
    id: Uuid,
    title: String,
    repo: String,
    agent: Agent,
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    created_at: DateTime<Utc>,
    worker_id: String,
    machine: String,
    /// Agents its machine has. Replays run there, where the starting snapshot is.
    agents: Vec<Agent>,
}

#[derive(Debug, Deserialize)]
struct ReplayableQuery {
    repo: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct CreateBatchRequest {
    run_ids: Vec<Uuid>,
    targets: Vec<ReplayTarget>,
    #[serde(default)]
    reviewer: Option<Value>,
}

/// How one model did across the batch.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Standing {
    agent: Agent,
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    /// Tasks it earned Ship on, of the `judged` ones.
    shipped: usize,
    /// Tasks with a verdict from the judge, or that it failed to finish.
    judged: usize,
    /// Of `judged`, the ones it failed to finish.
    failed: usize,
    pending: usize,
    /// Not compared: stopped, not judged blind by the judge on both sides, or another starting point.
    left_out: usize,
    /// Tasks where the original was judged too, and how many each side shipped.
    paired: usize,
    paired_shipped: usize,
    original_shipped: usize,
    /// Cost over the paired tasks it finished, where both sides reported one.
    cost_tasks: usize,
    cost_usd: f64,
    original_cost_usd: f64,
    /// Time over the paired tasks it finished, where both sides have one.
    time_tasks: usize,
    duration_ms: i64,
    original_duration_ms: i64,
    /// The judge is this same agent and model.
    self_judged: bool,
    /// The judge is the agent and model that did some of the originals.
    original_self_judged: bool,
    /// `running`, `too_few`, `holds_up` or `falls_short`.
    outcome: &'static str,
}

#[derive(Debug, Serialize)]
struct BatchDetail {
    id: Uuid,
    repos: Vec<String>,
    created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    judge: Option<Judge>,
    active: bool,
    standings: Vec<Standing>,
    /// One per task, newest task first.
    benchmarks: Vec<BenchmarkDetail>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Outcome {
    Pending,
    Judged { shipped: bool },
    Failed,
    LeftOut,
}

fn outcome(e: &BenchmarkEntry) -> Outcome {
    match e.status {
        RunStatus::Queued | RunStatus::Running => return Outcome::Pending,
        RunStatus::Stopped => return Outcome::LeftOut,
        // It never faced the same code, whatever became of it.
        _ if e.same_start == Some(false) => return Outcome::LeftOut,
        RunStatus::Failed => return Outcome::Failed,
        RunStatus::Succeeded => {}
    }
    match e.review_status {
        Some(RunStatus::Queued | RunStatus::Running) => Outcome::Pending,
        Some(RunStatus::Succeeded) if e.review_blind && e.judge_matches != Some(false) => {
            match e.verdict.as_ref().and_then(|v| v.get("verdict")).and_then(Value::as_str) {
                Some("ship") => Outcome::Judged { shipped: true },
                Some("fix" | "start_over") => Outcome::Judged { shipped: false },
                _ => Outcome::LeftOut,
            }
        }
        _ => Outcome::LeftOut,
    }
}

/// One standing per candidate position, over every benchmark in the batch.
fn standings(benchmarks: &[BenchmarkDetail]) -> Vec<Standing> {
    let Some(first) = benchmarks.first() else { return Vec::new() };
    first.entries.iter().filter(|e| !e.is_baseline).map(|c| standing(benchmarks, c)).collect()
}

fn standing(benchmarks: &[BenchmarkDetail], candidate: &BenchmarkEntry) -> Standing {
    let mut s = Standing {
        agent: candidate.agent,
        model: candidate.model.clone(),
        effort: candidate.effort.clone(),
        shipped: 0,
        judged: 0,
        failed: 0,
        pending: 0,
        left_out: 0,
        paired: 0,
        paired_shipped: 0,
        original_shipped: 0,
        cost_tasks: 0,
        cost_usd: 0.0,
        original_cost_usd: 0.0,
        time_tasks: 0,
        duration_ms: 0,
        original_duration_ms: 0,
        self_judged: false,
        original_self_judged: false,
        outcome: "running",
    };
    for b in benchmarks {
        let Some(e) = b.entries.iter().find(|e| !e.is_baseline && e.position == candidate.position) else { continue };
        let original = b.entries.iter().find(|e| e.is_baseline);
        let theirs = original.map(outcome);
        let mine = outcome(e);
        let shipped = match mine {
            Outcome::Pending => {
                s.pending += 1;
                continue;
            }
            Outcome::LeftOut => {
                s.left_out += 1;
                continue;
            }
            Outcome::Failed => false,
            Outcome::Judged { shipped } => shipped,
        };
        s.judged += 1;
        s.shipped += usize::from(shipped);
        // The answer isn't in until the original has its verdict as well.
        if theirs == Some(Outcome::Pending) {
            s.pending += 1;
        }
        let (Some(original), Some(Outcome::Judged { shipped: original_shipped })) = (original, theirs) else {
            if theirs != Some(Outcome::Pending) {
                s.left_out += 1;
            }
            continue;
        };
        s.paired += 1;
        s.paired_shipped += usize::from(shipped);
        s.original_shipped += usize::from(original_shipped);
        s.original_self_judged |= original.self_judged;
        // Crashing after a second is neither fast nor cheap.
        if mine == Outcome::Failed {
            s.failed += 1;
            continue;
        }
        s.self_judged |= e.self_judged;
        if let (Some(mine), Some(theirs)) = (e.cost_usd, original.cost_usd) {
            s.cost_tasks += 1;
            s.cost_usd += mine;
            s.original_cost_usd += theirs;
        }
        if let (Some(mine), Some(theirs)) = (e.duration_ms, original.duration_ms) {
            s.time_tasks += 1;
            s.duration_ms += mine;
            s.original_duration_ms += theirs;
        }
    }
    s.outcome = if s.pending > 0 {
        "running"
    } else if s.paired < MIN_PAIRED {
        "too_few"
    } else if s.paired_shipped >= s.original_shipped && s.paired_shipped * 2 >= s.paired {
        // Matching originals that mostly didn't ship either is no reason to switch.
        "holds_up"
    } else {
        "falls_short"
    };
    s
}

/// The caller's past tasks that can be compared fairly, newest first: one message, done in
/// its own worktree, that changed files, and whose machine still has the starting snapshot.
/// Follow-ups, attachments and forked conversations are out, because a replay only gets
/// the first message.
async fn replayable(pool: &PgPool, caller: &Caller, repo: Option<&str>, ids: Option<&[Uuid]>, limit: i64) -> sqlx::Result<Vec<ReplayableTask>> {
    let rows = sqlx::query(
        "SELECT r.id, COALESCE(r.title, r.task) AS title, r.repo, r.agent, r.model, r.effort, r.created_at,
                w.id AS worker_id, w.display_name, w.capabilities
         FROM runs r JOIN workers w ON w.id = r.worker_id AND w.org_id = r.org_id
         WHERE r.org_id = $1 AND r.created_by IS NOT DISTINCT FROM $2 AND w.owner_id IS NOT DISTINCT FROM $2
           AND ($3::text IS NULL OR r.repo = $3)
           AND ($4::uuid[] IS NULL OR r.id = ANY($4))
           AND r.parent_id IS NULL AND r.kind = 'agent' AND r.review_of IS NULL AND r.status = 'succeeded'
           AND r.isolation = 'worktree' AND r.permission_mode IS DISTINCT FROM 'plan'
           AND r.archived_at IS NULL AND r.forked_from IS NULL AND r.context IS NULL AND r.room_id IS NULL
           AND COALESCE(jsonb_array_length(r.images), 0) = 0 AND COALESCE(jsonb_array_length(r.files), 0) = 0
           AND NOT EXISTS (SELECT 1 FROM runs f WHERE f.parent_id = r.id AND f.review_of IS NULL
                            AND f.kind IN ('agent', 'restore', 'integrate'))
           AND r.batch_id IS NULL AND NOT EXISTS (SELECT 1 FROM benchmark_runs br WHERE br.run_id = r.id AND NOT br.is_baseline)
           AND EXISTS (SELECT 1 FROM run_events e WHERE e.run_id = r.id AND e.kind = 'snapshot' AND e.payload->>'before' IS NOT NULL)
           AND EXISTS (SELECT 1 FROM run_events e WHERE e.run_id = r.id AND e.kind = 'diff'
                        AND COALESCE(e.payload->'total'->>'file_count', e.payload->'turn'->>'file_count', '0') <> '0')
         ORDER BY r.created_at DESC LIMIT $5",
    )
    .bind(caller.org_id())
    .bind(caller.user_id())
    .bind(repo)
    .bind(ids)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let caps: Capabilities = serde_json::from_value(r.get("capabilities")).unwrap_or_default();
            let mut agents = caps.agents.runnable();
            if agents.is_empty() {
                agents.push(Agent::Claude);
            }
            Some(ReplayableTask {
                id: r.get("id"),
                title: sidefleet_core::first_line(r.get("title")).chars().take(200).collect(),
                repo: r.get("repo"),
                agent: Agent::parse(r.get("agent"))?,
                model: r.get("model"),
                effort: r.get("effort"),
                created_at: r.get("created_at"),
                worker_id: r.get("worker_id"),
                machine: r.get("display_name"),
                agents,
            })
        })
        .collect())
}

async fn list_replayable(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<ReplayableQuery>,
) -> Result<Json<Vec<ReplayableTask>>, ApiError> {
    let repo = q.repo.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let limit = q.limit.unwrap_or(MAX_TASKS as i64).clamp(1, MAX_REPLAYABLE);
    Ok(Json(replayable(&state.pool, &caller, repo, None, limit).await?))
}

async fn create_batch(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(req): Json<CreateBatchRequest>,
) -> Result<(StatusCode, Json<BatchDetail>), ApiError> {
    let bad = |m: String| ApiError(StatusCode::BAD_REQUEST, m);
    let mut seen = HashSet::new();
    let ids: Vec<Uuid> = req.run_ids.iter().copied().filter(|id| seen.insert(*id)).collect();
    if ids.is_empty() || ids.len() > MAX_TASKS {
        return Err(bad(format!("pick 1 to {MAX_TASKS} tasks to replay")));
    }
    if req.targets.len() > MAX_TARGETS {
        return Err(bad(format!("replay a batch on at most {MAX_TARGETS} models at a time")));
    }
    let targets = benchmarks::parse_targets(&req.targets)?;
    let mut picked = HashSet::new();
    if targets.iter().any(|t| {
        let model = if t.model.is_empty() { db::default_model(t.agent) } else { t.model.as_str() };
        !picked.insert((t.agent.as_str(), model, t.effort.as_deref()))
    }) {
        return Err(bad("the same model is picked twice".into()));
    }
    let reviewer = match &req.reviewer {
        None => ReviewSetting::Auto,
        Some(v) => review::parse_setting(v).map_err(bad)?,
    };
    if matches!(reviewer, ReviewSetting::Off) {
        return Err(bad("a batch needs a reviewer: its answer is how many tasks earned Ship".into()));
    }

    let tasks = replayable(&state.pool, &caller, None, Some(&ids), ids.len() as i64).await?;
    if tasks.len() < ids.len() {
        let n = ids.len() - tasks.len();
        return Err(bad(format!(
            "{n} of these tasks can't be replayed fairly; a task needs one message, its own worktree and changed files"
        )));
    }
    for t in &tasks {
        if let Some(missing) = targets.iter().find(|x| !t.agents.contains(&x.agent)) {
            return Err(bad(format!(
                "{} has the files \"{}\" started from, but not {}; leave that task or model out",
                t.machine,
                t.title,
                missing.agent.display_name()
            )));
        }
    }

    let mut sources = Vec::with_capacity(tasks.len());
    for t in &tasks {
        let source = db::get_run(&state.pool, caller.org_id(), t.id)
            .await?
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "run not found".into()))?;
        benchmarks::check_source(&caller, &source)?;
        let plan = benchmarks::plan_replay(&state, &caller, &source, &targets, None).await?;
        sources.push((source, plan));
    }
    let entry_agents: Vec<Agent> = sources.iter().map(|(s, _)| s.agent).chain(targets.iter().map(|t| t.agent)).collect();
    let pins: Vec<Option<String>> = sources.iter().flat_map(|(_, plan)| plan.iter().map(|p| p.pinned.clone())).collect();
    let judge = benchmarks::resolve_judge(&state, &caller, reviewer, &entry_agents, &pins).await?;
    // Without its judge a task can't count, and the replays would have run for nothing.
    if let ReviewSetting::Agent { agent, .. } = &judge {
        let mut checked = HashSet::new();
        for t in tasks.iter().filter(|t| checked.insert(t.worker_id.as_str())) {
            let caps = review::worker_info(&state.pool, caller.org_id(), &t.worker_id).await?.map(|(_, caps)| caps).unwrap_or_default();
            if !review::runnable_reviewers(&state.pool, caller.org_id(), &t.worker_id, &caps).await?.0.contains(agent) {
                return Err(bad(format!(
                    "{} can't judge on {} right now (missing, signed out or at its usage limit); pick another judge or leave that machine's tasks out",
                    agent.display_name(),
                    t.machine
                )));
            }
        }
    }

    let batch_id = Uuid::new_v4();
    let mut tx = state.pool.begin().await?;
    let mut events = Vec::new();
    for (source, plan) in &sources {
        events.extend(benchmarks::insert_replay(&mut tx, &caller, source, plan, &judge, Some(batch_id)).await?.1);
    }
    tx.commit().await?;
    for ev in events {
        state.events.publish(ev);
    }
    for (source, _) in &sources {
        benchmarks::judge_original(&state, &caller, source, &judge, Some(batch_id)).await;
    }
    tracing::info!(batch = %batch_id, tasks = sources.len(), models = targets.len(), "batch replay queued");
    let detail = load(&state, &caller, batch_id).await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

async fn load(state: &AppState, caller: &Caller, id: Uuid) -> Result<BatchDetail, ApiError> {
    let org = caller.org_id();
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT b.id FROM benchmarks b JOIN runs r ON r.id = b.source_run_id
         WHERE b.batch_id = $1 AND b.org_id = $2 ORDER BY r.created_at DESC, b.id",
    )
    .bind(id)
    .bind(org)
    .fetch_all(&state.pool)
    .await?;
    let overrides = benchmarks::load_price_overrides(&state.pool, org).await?;
    let mut items = Vec::with_capacity(ids.len());
    for b in ids {
        items.extend(benchmarks::load_benchmark_with_overrides(state, org, b, &overrides).await?);
    }
    let Some(first) = items.first() else {
        return Err(ApiError(StatusCode::NOT_FOUND, "batch not found".into()));
    };
    let mut repos: Vec<String> = items.iter().map(|b| b.repo.clone()).collect();
    repos.sort();
    repos.dedup();
    // Entries that won't count still run until they're done.
    let going = |s: &RunStatus| !s.is_terminal();
    let active = items.iter().flat_map(|b| &b.entries).any(|e| going(&e.status) || e.review_status.as_ref().is_some_and(going));
    Ok(BatchDetail { id, repos, created_at: first.created_at, judge: first.judge.clone(), active, standings: standings(&items), benchmarks: items })
}

async fn get_batch(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<BatchDetail>, ApiError> {
    Ok(Json(load(&state, &caller, id).await?))
}

/// Stopping or removing a batch ends its runs, so it takes the person who started it or an org owner.
async fn own_batch(state: &AppState, caller: &Caller, id: Uuid) -> Result<(), ApiError> {
    let by: Option<Option<Uuid>> = sqlx::query_scalar("SELECT created_by FROM benchmarks WHERE batch_id = $1 AND org_id = $2 LIMIT 1")
        .bind(id)
        .bind(caller.org_id())
        .fetch_optional(&state.pool)
        .await?;
    match by {
        None => Err(ApiError(StatusCode::NOT_FOUND, "batch not found".into())),
        Some(by) if by == caller.user_id() || caller.is_owner() => Ok(()),
        Some(_) => Err(ApiError(StatusCode::FORBIDDEN, "a teammate started this batch; ask them or an owner to stop it".into())),
    }
}

/// Stop everything the batch still has queued or running.
async fn stop_all(state: &AppState, org: Uuid, id: Uuid) -> sqlx::Result<()> {
    // From here on a replay that finishes doesn't queue its review.
    sqlx::query("UPDATE benchmarks SET stopped_at = COALESCE(stopped_at, now()) WHERE batch_id = $1 AND org_id = $2")
        .bind(id)
        .bind(org)
        .execute(&state.pool)
        .await?;
    // One that runs into a usage limit in the meantime is queued again, so look twice.
    for _ in 0..2 {
        let runs: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM runs WHERE batch_id = $1 AND org_id = $2 AND status IN ('queued', 'running') AND NOT stop_requested",
        )
        .bind(id)
        .bind(org)
        .fetch_all(&state.pool)
        .await?;
        if runs.is_empty() {
            break;
        }
        for run in runs {
            if let Some((_, Some(ev))) = db::request_stop(&state.pool, org, run).await? {
                state.events.publish(ev);
            }
        }
    }
    Ok(())
}

async fn stop_batch(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<BatchDetail>, ApiError> {
    own_batch(&state, &caller, id).await?;
    stop_all(&state, caller.org_id(), id).await?;
    tracing::info!(batch = %id, "batch replay stopped");
    Ok(Json(load(&state, &caller, id).await?))
}

/// Remove the batch. Its replays are archived, or they would all turn up in the task list;
/// ones someone pinned or carried on stay.
async fn delete_batch(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    own_batch(&state, &caller, id).await?;
    let org = caller.org_id();
    stop_all(&state, org, id).await?;
    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "UPDATE runs r SET archived_at = now()
          WHERE r.batch_id = $1 AND r.org_id = $2 AND r.parent_id IS NULL AND r.archived_at IS NULL AND r.pinned_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM runs f WHERE f.parent_id = r.id AND f.review_of IS NULL)",
    )
    .bind(id)
    .bind(org)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM benchmarks WHERE batch_id = $1 AND org_id = $2").bind(id).bind(org).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An entry that finished and got `verdict` from the judge.
    fn entry(position: i32, verdict: &str, cost: f64) -> BenchmarkEntry {
        serde_json::from_value(json!({
            "run_id": Uuid::new_v4(), "is_baseline": position == 0, "position": position,
            "agent": if position == 0 { "claude" } else { "opencode" }, "model": format!("m{position}"),
            "status": "succeeded", "created_at": Utc::now(), "duration_ms": 1000,
            "review_status": "succeeded", "review_blind": true, "verdict": {"verdict": verdict}, "judge_matches": true, "same_start": true,
            "input_tokens": 0, "output_tokens": 0, "cache_read_tokens": 0, "cache_write_tokens": 0, "reasoning_tokens": 0,
            "cost_usd": cost, "diff_files": 1, "diff_added": 1, "diff_removed": 0, "used_snapshot": true, "self_judged": false
        }))
        .unwrap()
    }

    fn task(entries: Vec<BenchmarkEntry>) -> BenchmarkDetail {
        BenchmarkDetail {
            id: Uuid::new_v4(),
            source_run_id: Uuid::new_v4(),
            repo: "acme/app".into(),
            task: "t".into(),
            title: None,
            reviewer: None,
            judge: None,
            judges_differ: false,
            batch_id: None,
            batch_size: None,
            created_at: Utc::now(),
            entries,
        }
    }

    fn pairs(verdicts: &[(&str, &str)]) -> Vec<BenchmarkDetail> {
        verdicts.iter().map(|(original, candidate)| task(vec![entry(0, original, 1.0), entry(1, candidate, 0.25)])).collect()
    }

    #[test]
    fn a_model_that_ships_as_many_as_the_originals_holds_up() {
        let s = standings(&pairs(&[("ship", "ship"), ("ship", "ship"), ("fix", "ship"), ("ship", "fix"), ("ship", "ship")]));
        assert_eq!(s.len(), 1);
        let s = &s[0];
        assert_eq!((s.shipped, s.judged, s.paired, s.original_shipped), (4, 5, 5, 4));
        assert_eq!((s.cost_tasks, s.cost_usd, s.original_cost_usd), (5, 1.25, 5.0));
        assert_eq!(s.outcome, "holds_up");
    }

    #[test]
    fn a_model_falls_short_when_it_ships_fewer_or_hardly_any() {
        let fewer = standings(&pairs(&[("ship", "ship"), ("ship", "ship"), ("ship", "ship"), ("ship", "fix"), ("ship", "ship")]));
        assert_eq!(fewer[0].outcome, "falls_short");
        // Tying with originals that didn't ship either is no recommendation.
        let neither = standings(&pairs(&[("fix", "fix"); 5]));
        assert_eq!(neither[0].outcome, "falls_short");
    }

    #[test]
    fn few_tasks_give_no_answer() {
        assert_eq!(standings(&pairs(&[("ship", "ship"); 4]))[0].outcome, "too_few");
    }

    #[test]
    fn failures_count_against_a_model_and_unfair_comparisons_are_left_out() {
        let mut b = pairs(&[("ship", "ship"); 8]);
        b[0].entries[1].status = RunStatus::Failed;
        b[1].entries[1].judge_matches = Some(false);
        b[2].entries[1].same_start = Some(false);
        b[3].entries[1].status = RunStatus::Stopped;
        b[4].entries[1].verdict = Some(json!({"verdict": "unknown"}));
        // The original was only reviewed by someone who knew who did it: nothing to compare with.
        b[5].entries[0].review_blind = false;
        let s = &standings(&b)[0];
        assert_eq!((s.judged, s.shipped, s.failed, s.left_out, s.paired, s.original_shipped), (4, 3, 1, 5, 3, 3));
        // A crash on a task whose original wasn't judged is left out, not counted twice.
        b[5].entries[1].status = RunStatus::Failed;
        let s2 = &standings(&b)[0];
        assert_eq!((s2.failed, s2.left_out, s2.paired), (1, 5, 3));
        // Failing in a second made it neither faster nor cheaper.
        assert_eq!((s.cost_tasks, s.time_tasks), (2, 2));
        assert_eq!(s.outcome, "too_few");
    }

    #[test]
    fn it_is_running_until_the_original_is_judged_too() {
        let mut b = pairs(&[("ship", "ship"); 6]);
        b[0].entries[0].review_status = Some(RunStatus::Running);
        assert_eq!(standings(&b)[0].outcome, "running");
    }
}
