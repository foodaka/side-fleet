//! Postgres access. Plain `sqlx::query` (no compile-time macros) so the
//! workspace builds without a database.

use sidefleet_core::{Agent, AuthoredPr, Capabilities, FileRef, FileUpload, ImageRef, ImageUpload, MergeRequest, PrCheck, PrReport, PrRequest, Run, RunEvent, RunStatus, RunSummary, Slots, UsageLimit, Worker, WorktreeCleanupRequest, WorktreeCleanupResult};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

fn row_to_run(r: &PgRow) -> Run {
    let status: String = r.get("status");
    Run {
        id: r.get("id"),
        task: r.get("task"),
        title: r.get("title"),
        agent: Agent::parse(r.get::<&str, _>("agent")).unwrap_or(Agent::Claude),
        model: r.get("model"),
        effort: r.get("effort"),
        repo: r.get("repo"),
        status: RunStatus::parse(&status).unwrap_or(RunStatus::Failed),
        worker_id: r.get("worker_id"),
        stop_requested: r.get("stop_requested"),
        created_at: r.get("created_at"),
        started_at: r.get("started_at"),
        finished_at: r.get("finished_at"),
        result: r.get("result"),
        parent_id: r.get("parent_id"),
        session_id: r.get("session_id"),
        resume_session_id: r.get("resume_session_id"),
        pinned_worker_id: r.get("pinned_worker_id"),
        permission_mode: r.get("permission_mode"),
        isolation: r.get("isolation"),
        failover: r.get("failover"),
        moved_from: r.get("moved_from"),
        resume_from_branch: r.get("resume_from_branch"),
        images: serde_json::from_value(r.get("images")).unwrap_or_default(),
        files: serde_json::from_value(r.get("files")).unwrap_or_default(),
        kind: r.get("kind"),
        restore_to: r.get("restore_to"),
        forked_from: r.get("forked_from"),
        fork_commit: r.get("fork_commit"),
        context: r.get("context"),
        archived_at: r.get("archived_at"),
        snoozed_until: r.get("snoozed_until"),
        pinned_at: r.get("pinned_at"),
        pr: r.get::<Option<Value>, _>("pr").and_then(|v| serde_json::from_value(v).ok()),
        created_by: r.get("created_by"),
        room_id: r.get("room_id"),
        start_at: r.get("start_at"),
        enforcement: None,
        review_of: r.get("review_of"),
        review: r.get("review"),
        verdict: r.get("verdict"),
        budget_id: r.get("budget_id"),
        budget_cap_micros: r.get("budget_cap_micros"),
    }
}

fn row_to_event(r: &PgRow) -> RunEvent {
    RunEvent {
        run_id: r.get("run_id"),
        seq: r.get("seq"),
        kind: r.get("kind"),
        payload: r.get("payload"),
        at: r.get("at"),
    }
}

pub async fn set_update_requested(pool: &PgPool, org: Uuid, id: &str, value: bool) -> sqlx::Result<bool> {
    let res = sqlx::query("UPDATE workers SET update_requested = $2 WHERE id = $1 AND org_id = $3")
        .bind(id)
        .bind(value)
        .bind(org)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() == 1)
}

/// The build machine `id` ran when it last started an update, if it ever did.
pub async fn updated_from(pool: &PgPool, org: Uuid, id: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT updated_from FROM workers WHERE id = $1 AND org_id = $2").bind(id).bind(org).fetch_optional(pool).await.map(Option::flatten)
}

/// The commit in a build string such as `0.1.0 (2026-11-25 6c37830ab)`, without the `+`
/// that marks local changes; None when the build doesn't name one.
fn build_commit(build: &str) -> Option<&str> {
    let inner = build.rsplit_once('(')?.1.strip_suffix(')')?;
    let sha = inner.rsplit(' ').next()?.trim_end_matches('+');
    (sha.len() >= 7 && sha.chars().all(|c| c.is_ascii_hexdigit())).then_some(sha)
}

/// Whether a machine on build `worker` is behind the control plane on build `server`.
/// Builds are compared by commit: the date only says when it was compiled. When either
/// commit is unknown there is no telling, so it isn't. `updated_from` is the build it ran
/// when it last updated: still on it, that update found nothing newer to install.
pub fn is_outdated(worker: &str, server: &str, updated_from: Option<&str>) -> bool {
    if worker.is_empty() || updated_from == Some(worker) {
        return false;
    }
    match (build_commit(worker), build_commit(server)) {
        (Some(w), Some(s)) => !(w.starts_with(s) || s.starts_with(w)),
        _ => false,
    }
}

/// Whether someone asked machine `id` to update, from any of the orgs it serves.
pub async fn update_requested(pool: &PgPool, orgs: &[Uuid], id: &str) -> sqlx::Result<bool> {
    let row = sqlx::query("SELECT bool_or(update_requested) AS u FROM workers WHERE id = $1 AND org_id = ANY($2)").bind(id).bind(orgs).fetch_one(pool).await?;
    Ok(row.get::<Option<bool>, _>("u").unwrap_or(false))
}

/// Ask machine `id` for a preview or a removal; a new request drops the old preview. False
/// when there is no such machine or it is in the middle of removing.
pub async fn request_worktree_cleanup(pool: &PgPool, org: Uuid, id: &str, request: &WorktreeCleanupRequest) -> sqlx::Result<bool> {
    let res = sqlx::query(
        "UPDATE workers SET worktree_cleanup_request = $1, worktree_preview = NULL
         WHERE id = $2 AND org_id = $3 AND (worktree_cleanup_request IS NULL OR worktree_cleanup_request->>'mode' <> 'remove')",
    )
    .bind(json!(request))
    .bind(id)
    .bind(org)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// What machine `id` has been asked to do with its worktrees, from any of the orgs it
/// serves. A removal first, so a preview from another org can't delay it.
pub async fn pending_worktree_cleanup(pool: &PgPool, orgs: &[Uuid], id: &str) -> sqlx::Result<Option<WorktreeCleanupRequest>> {
    let row: Option<Value> = sqlx::query_scalar(
        "SELECT worktree_cleanup_request FROM workers WHERE id = $1 AND org_id = ANY($2) AND worktree_cleanup_request IS NOT NULL
         ORDER BY (worktree_cleanup_request->>'mode' = 'remove') DESC LIMIT 1",
    )
    .bind(id)
    .bind(orgs)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|v| serde_json::from_value(v).ok()))
}

/// Machine `id`'s pending mode, latest preview and latest cleanup; `None` if it isn't in this org.
pub async fn worktree_cleanup(pool: &PgPool, org: Uuid, id: &str) -> sqlx::Result<Option<(Option<String>, Option<Value>, Option<Value>)>> {
    let row = sqlx::query("SELECT worktree_cleanup_request->>'mode' AS pending, worktree_preview, worktree_cleanup FROM workers WHERE id = $1 AND org_id = $2")
        .bind(id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| (r.get("pending"), r.get("worktree_preview"), r.get("worktree_cleanup"))))
}

/// Record what the machine found in every org it serves, since any of them may have asked.
/// A preview only clears a preview request, so it can't swallow a removal asked for meanwhile.
pub async fn finish_worktree_cleanup(pool: &PgPool, orgs: &[Uuid], id: &str, token_hash: &str, result: &WorktreeCleanupResult) -> sqlx::Result<()> {
    let sql = match result {
        WorktreeCleanupResult::Preview(_) => {
            "UPDATE workers SET worktree_preview = $1,
                 worktree_cleanup_request = CASE WHEN worktree_cleanup_request->>'mode' = 'preview' THEN NULL ELSE worktree_cleanup_request END
             WHERE id = $2 AND token_hash = $3 AND org_id = ANY($4)"
        }
        WorktreeCleanupResult::Removed(_) => {
            "UPDATE workers SET worktree_cleanup = $1, worktree_cleanup_request = NULL WHERE id = $2 AND token_hash = $3 AND org_id = ANY($4)"
        }
    };
    let mut stored = match result {
        WorktreeCleanupResult::Preview(p) => json!(p),
        WorktreeCleanupResult::Removed(r) => json!(r),
    };
    stored["at"] = json!(Utc::now());
    sqlx::query(sql).bind(stored).bind(id).bind(token_hash).bind(orgs).execute(pool).await?;
    Ok(())
}

/// What each of these threads is called: its topic, else the first line of its task.
pub async fn task_titles(pool: &PgPool, org: Uuid, ids: &[Uuid]) -> sqlx::Result<std::collections::HashMap<Uuid, String>> {
    let rows = sqlx::query("SELECT id, COALESCE(title, task) AS task FROM runs WHERE org_id = $1 AND id = ANY($2)").bind(org).bind(ids).fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let task: String = r.get("task");
            (r.get("id"), sidefleet_core::first_line(&task).chars().take(120).collect())
        })
        .collect())
}

/// Of the runs machine `id` says it is executing, those already over here: stopped
/// on the page while it was stuck, or finished by the reaper. It should end them.
pub async fn finished_runs(pool: &PgPool, orgs: &[Uuid], id: &str, active: &[Uuid]) -> sqlx::Result<Vec<Uuid>> {
    if active.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar(
        "SELECT id FROM runs WHERE id = ANY($1) AND org_id = ANY($2) AND worker_id = $3
           AND status IN ('succeeded', 'failed', 'stopped')",
    )
    .bind(active)
    .bind(orgs)
    .bind(id)
    .fetch_all(pool)
    .await
}

fn row_to_worker(r: &PgRow) -> Worker {
    let caps: Value = r.get("capabilities");
    Worker {
        id: r.get("id"),
        display_name: r.get("display_name"),
        capabilities: serde_json::from_value(caps).unwrap_or_default(),
        last_heartbeat_at: r.get("last_heartbeat_at"),
    }
}

const RUN_COLS: &str =
    "id, task, title, agent, model, effort, repo, status, worker_id, stop_requested, created_at, started_at, finished_at, result, parent_id, session_id, resume_session_id, pinned_worker_id, permission_mode, isolation, failover, moved_from, resume_from_branch, images, files, kind, restore_to, forked_from, fork_commit, context, archived_at, snoozed_until, pinned_at, pr, created_by, room_id, start_at, review_of, review, verdict, budget_id, budget_cap_micros";

/// Append an event inside `tx`. The caller must already hold the run row lock
/// (`SELECT ... FOR UPDATE`) so seq assignment is serialised per run.
pub(crate) async fn append_event_locked(
    tx: &mut Transaction<'_, Postgres>,
    run_id: Uuid,
    kind: &str,
    payload: &Value,
) -> sqlx::Result<RunEvent> {
    let row = sqlx::query(
        "INSERT INTO run_events (run_id, seq, kind, payload)
         VALUES ($1, (SELECT COALESCE(MAX(seq) + 1, 0) FROM run_events WHERE run_id = $1), $2, $3)
         RETURNING run_id, seq, kind, payload, at",
    )
    .bind(run_id)
    .bind(kind)
    .bind(payload)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row_to_event(&row))
}

/// Lock a run row. With `org`, a run of another org is treated as missing.
pub(crate) async fn lock_run(tx: &mut Transaction<'_, Postgres>, org: Option<Uuid>, run_id: Uuid) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!("SELECT {RUN_COLS} FROM runs WHERE id = $1 AND ($2::uuid IS NULL OR org_id = $2) FOR UPDATE"))
        .bind(run_id)
        .bind(org)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.as_ref().map(row_to_run))
}

fn status_payload(status: RunStatus) -> Value {
    json!({ "status": status.as_str() })
}

/// A task to queue (validated by the route).
pub struct NewRun<'a> {
    pub task: &'a str,
    pub agent: Agent,
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub repo: &'a str,
    pub permission_mode: Option<&'a str>,
    pub isolation: &'a str,
    pub pinned_worker_id: Option<&'a str>,
    pub failover: bool,
    pub images: &'a [ImageUpload],
    pub files: &'a [FileUpload],
    /// Who starts it: only their machines run it.
    pub created_by: Option<Uuid>,
    /// For a room's task: the room, its brief for the agent, and the room branch to start from.
    pub room_id: Option<Uuid>,
    pub context: Option<&'a str>,
    pub resume_from_branch: Option<&'a str>,
    /// Start later: no machine claims it before then.
    pub start_at: Option<DateTime<Utc>>,
    /// Resolved cross-model review setting stored on the root run (None = off).
    pub review: Option<Value>,
}

pub async fn create_run(pool: &PgPool, org: Uuid, new: NewRun<'_>) -> sqlx::Result<(Run, RunEvent)> {
    let NewRun { task, agent, model, effort, repo, permission_mode, isolation, pinned_worker_id, failover, images, files, created_by, room_id, context, resume_from_branch, start_at, review } = new;
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    let row = sqlx::query(&format!(
        "INSERT INTO runs (id, task, model, repo, status, permission_mode, isolation, pinned_worker_id, agent, failover, images, org_id, effort,
                           created_by, room_id, context, resume_from_branch, start_at, review)
         VALUES ($1, $2, $3, $4, 'queued', $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18) RETURNING {RUN_COLS}"
    ))
    .bind(id)
    .bind(task)
    .bind(model)
    .bind(repo)
    .bind(permission_mode)
    .bind(isolation)
    .bind(pinned_worker_id)
    .bind(agent.as_str())
    .bind(failover)
    .bind(json!([]))
    .bind(org)
    .bind(effort)
    .bind(created_by)
    .bind(room_id)
    .bind(context)
    .bind(resume_from_branch)
    .bind(start_at)
    .bind(review)
    .fetch_one(&mut *tx)
    .await?;
    let mut run = row_to_run(&row);
    run.images = attach_uploads(&mut tx, id, images).await?;
    run.files = attach_files(&mut tx, id, files).await?;
    let mut payload = json!({"status": "queued", "task": task});
    if let Some(at) = start_at {
        payload["start_at"] = json!(at);
    }
    let ev = append_event_locked(&mut tx, id, "status", &payload).await?;
    tx.commit().await?;
    Ok((run, ev))
}

/// Start a scheduled task now instead of at its time. Returns the run (unchanged
/// if it is not waiting for its start time) and the event to broadcast, or None
/// if there is no such run.
pub async fn start_now(pool: &PgPool, org: Uuid, run_id: Uuid) -> sqlx::Result<Option<(Run, Option<RunEvent>)>> {
    let mut tx = pool.begin().await?;
    let Some(run) = lock_run(&mut tx, Some(org), run_id).await? else {
        return Ok(None);
    };
    if run.status != RunStatus::Queued || run.start_at.is_none_or(|at| at <= Utc::now()) {
        tx.commit().await?;
        return Ok(Some((run, None)));
    }
    let row = sqlx::query(&format!("UPDATE runs SET start_at = NULL WHERE id = $1 RETURNING {RUN_COLS}")).bind(run_id).fetch_one(&mut *tx).await?;
    // A queued status again: the page drops the schedule, and waiting claims look again.
    let ev = append_event_locked(&mut tx, run_id, "status", &json!({"status": "queued", "started_early": true})).await?;
    tx.commit().await?;
    Ok(Some((row_to_run(&row), Some(ev))))
}

/// Archive or unarchive the thread `run_id` belongs to. Returns its root, or None if there is no such run.
pub async fn set_archived(pool: &PgPool, org: Uuid, run_id: Uuid, archived: bool) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!(
        "UPDATE runs SET archived_at = CASE WHEN $2 THEN COALESCE(archived_at, now()) END
         WHERE id = (SELECT COALESCE(parent_id, id) FROM runs WHERE id = $1 AND org_id = $3) RETURNING {RUN_COLS}"
    ))
    .bind(run_id)
    .bind(archived)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_run))
}

/// Pin or unpin the thread `run_id` belongs to. Returns its root, or None if there is no such run.
pub async fn set_pinned(pool: &PgPool, org: Uuid, run_id: Uuid, pinned: bool) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!(
        "UPDATE runs SET pinned_at = CASE WHEN $2 THEN COALESCE(pinned_at, now()) END
         WHERE id = (SELECT COALESCE(parent_id, id) FROM runs WHERE id = $1 AND org_id = $3) RETURNING {RUN_COLS}"
    ))
    .bind(run_id)
    .bind(pinned)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_run))
}

/// Name the thread `run_id` belongs to `title`. Returns its root, or None if there is no such run.
pub async fn set_title(pool: &PgPool, org: Uuid, run_id: Uuid, title: &str) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!(
        "UPDATE runs SET title = $2 WHERE id = (SELECT COALESCE(parent_id, id) FROM runs WHERE id = $1 AND org_id = $3) RETURNING {RUN_COLS}"
    ))
    .bind(run_id)
    .bind(title)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_run))
}

/// Snooze the thread `run_id` belongs to until `until`, or wake it (None). Returns its root,
/// or None if there is no such run.
pub async fn set_snoozed(pool: &PgPool, org: Uuid, run_id: Uuid, until: Option<DateTime<Utc>>) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!(
        "UPDATE runs SET snoozed_until = $2, snoozed_at = CASE WHEN $2 IS NULL THEN NULL ELSE now() END
         WHERE id = (SELECT COALESCE(parent_id, id) FROM runs WHERE id = $1 AND org_id = $3) RETURNING {RUN_COLS}"
    ))
    .bind(run_id)
    .bind(until)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_run))
}

/// Set the cross-model review setting on the thread `run_id` belongs to.
/// Returns its root run, or None if there is no such run.
pub async fn set_review(pool: &PgPool, org: Uuid, run_id: Uuid, review: Option<Value>) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!(
        "UPDATE runs SET review = $2
         WHERE id = (SELECT COALESCE(parent_id, id) FROM runs WHERE id = $1 AND org_id = $3) RETURNING {RUN_COLS}"
    ))
    .bind(run_id)
    .bind(review)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_run))
}

/// Wake a snoozed thread because it started waiting on you at `since`, after it was snoozed.
/// Returns whether it was woken.
pub async fn wake_if_snoozed_before(pool: &PgPool, root: Uuid, since: DateTime<Utc>) -> sqlx::Result<bool> {
    let r = sqlx::query("UPDATE runs SET snoozed_until = NULL, snoozed_at = NULL WHERE id = $1 AND snoozed_until IS NOT NULL AND snoozed_at < $2")
        .bind(root)
        .bind(since)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub enum FollowUpOutcome {
    Created(Box<Run>, RunEvent),
    NotFound,
    /// Already `MAX_QUEUED_MESSAGES` messages waiting in the thread.
    QueueFull,
    /// The model (or effort) isn't one the agent takes.
    BadModel(String),
    /// The thread's machine doesn't have the agent asked to switch to.
    AgentMissing(String),
}

/// Messages that may wait behind a running one in a thread.
pub const MAX_QUEUED_MESSAGES: usize = 10;

/// The session `agent` can continue in a thread: the latest one since the
/// thread last switched to that agent (optionally only one held by `worker`).
/// Review runs (`review_of IS NOT NULL`) are skipped so a review never breaks
/// the work agent's session, and a review never reuses an earlier review session.
pub fn session_for(thread: &[Run], agent: Agent, worker: Option<&str>) -> Option<String> {
    thread
        .iter()
        .rev()
        .filter(|r| r.review_of.is_none())
        .take_while(|r| r.agent == agent)
        .filter(|r| worker.is_none() || r.worker_id.as_deref() == worker)
        .find_map(|r| r.session_id.clone())
}

/// Continue a thread with a new message. The new run resumes the latest
/// session in the thread and is pinned to the worker that holds it. While an
/// earlier message is still queued or running, the new one waits behind it:
/// its session and machine are settled when it is claimed (`claim_run`).
///
/// With another `agent` than the thread's latest work message, the thread switches
/// agents: the new one starts a session of its own in the same worktree, with
/// a transcript of the thread so far (written at claim time, once the messages
/// before it have finished). A thread with no session to resume (its agent was
/// signed out, or its machine restarted, before it got going) carries on the same way.
#[allow(clippy::too_many_arguments)]
pub async fn create_follow_up(
    pool: &PgPool,
    org: Uuid,
    run_id: Uuid,
    task: &str,
    agent: Option<Agent>,
    model: Option<&str>,
    effort: Option<&str>,
    permission_mode: Option<&str>,
    images: &[ImageUpload],
    files: &[FileUpload],
    created_by: Option<Uuid>,
    context: Option<&str>,
    review_of: Option<Uuid>,
) -> sqlx::Result<FollowUpOutcome> {
    let Some(any) = get_run(pool, org, run_id).await? else {
        return Ok(FollowUpOutcome::NotFound);
    };
    let root_id = any.parent_id.unwrap_or(any.id);
    let mut tx = pool.begin().await?;
    if lock_run(&mut tx, Some(org), root_id).await?.is_none() {
        return Ok(FollowUpOutcome::NotFound);
    }
    let outcome = create_follow_up_tx(
        &mut tx,
        org,
        root_id,
        task,
        agent,
        model,
        effort,
        permission_mode,
        images,
        files,
        created_by,
        context,
        review_of,
        None,
    )
    .await?;
    if matches!(outcome, FollowUpOutcome::Created(..)) {
        tx.commit().await?;
    }
    Ok(outcome)
}

/// Budget inheritance for automatic benchmark judge reviews. Manual reviews, replies, and forks
/// always pass `None` so they never consume a benchmark budget.
#[derive(Debug, Clone)]
pub(crate) struct FollowUpBudget {
    pub budget_id: Uuid,
    pub cap_micros: i64,
    pub pinned_worker_id: String,
}

/// Inner [`create_follow_up`] running inside `tx`, with the thread's root row already locked.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_follow_up_tx(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    run_id: Uuid,
    task: &str,
    agent: Option<Agent>,
    model: Option<&str>,
    effort: Option<&str>,
    permission_mode: Option<&str>,
    images: &[ImageUpload],
    files: &[FileUpload],
    created_by: Option<Uuid>,
    context: Option<&str>,
    review_of: Option<Uuid>,
    budget: Option<FollowUpBudget>,
) -> sqlx::Result<FollowUpOutcome> {
    let Some(root_id) = sqlx::query_scalar::<_, Uuid>("SELECT COALESCE(parent_id, id) FROM runs WHERE id = $1 AND org_id = $2")
        .bind(run_id)
        .bind(org)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(FollowUpOutcome::NotFound);
    };
    let thread = thread_runs_tx(tx, org, root_id).await?;
    let Some(latest) = thread.last().cloned() else {
        return Ok(FollowUpOutcome::NotFound);
    };
    // Inherit agent, model, effort, permission mode, and failover from the latest work run
    // (not a review run), so a reply after a review goes back to the work agent in its mode.
    let work_latest = thread
        .iter()
        .rev()
        .find(|r| r.kind == "agent" && r.review_of.is_none())
        .cloned()
        .unwrap_or_else(|| latest.clone());
    let agent = agent.unwrap_or(work_latest.agent);
    // Without a model: the one this agent last used in a work run in the thread, else its default.
    let model = match model {
        Some(m) => m.to_string(),
        None => thread
            .iter()
            .rev()
            .find(|r| r.kind == "agent" && r.review_of.is_none() && r.agent == agent)
            .map(|r| r.model.clone())
            .unwrap_or_else(|| default_model(agent).into()),
    };
    if let Err(e) = agent.check_model(&model) {
        return Ok(FollowUpOutcome::BadModel(e));
    }
    // Without an effort: the one this agent last used in a work run in the thread; empty means its default.
    let effort = match effort {
        Some("") => None,
        Some(e) => Some(e.to_string()),
        None => thread
            .iter()
            .rev()
            .find(|r| r.kind == "agent" && r.review_of.is_none() && r.agent == agent)
            .and_then(|r| r.effort.clone()),
    };
    if let Some(Err(e)) = effort.as_deref().map(|e| agent.check_effort(e)) {
        return Ok(FollowUpOutcome::BadModel(e));
    }
    let busy = !latest.status.is_terminal();
    if busy && thread.iter().filter(|r| r.status == RunStatus::Queued).count() >= MAX_QUEUED_MESSAGES {
        return Ok(FollowUpOutcome::QueueFull);
    }
    // Without one (another agent spoke since, or none ever started), the message starts its own
    // with a transcript, written when it is claimed.
    // Review runs start in a fresh session (never resuming the author's conversation).
    let session = if review_of.is_some() { None } else { session_for(&thread, agent, None) };
    let machine = thread.iter().rev().find_map(|r| r.worker_id.clone());
    if agent != latest.agent || agent != work_latest.agent {
        if let Some(w) = &machine {
            if !worker_has_agent_tx(tx, org, w, agent).await? {
                return Ok(FollowUpOutcome::AgentMissing(w.clone()));
            }
        }
    }
    // Behind a busy run the session and machine may still change (or not exist yet): settle them at claim time.
    let session = if busy { None } else { session };
    let worker = if let Some(ref b) = budget {
        Some(b.pinned_worker_id.clone())
    } else if busy {
        None
    } else {
        machine
    };
    // Review runs and budgeted runs never fail over to another machine.
    let failover = if review_of.is_some() || budget.is_some() { false } else { work_latest.failover };
    let budget_id = budget.as_ref().map(|b| b.budget_id);
    let budget_cap_micros = budget.as_ref().map(|b| b.cap_micros);
    let id = Uuid::new_v4();
    let row = sqlx::query(&format!(
        "INSERT INTO runs (id, task, model, repo, status, parent_id, resume_session_id, pinned_worker_id, permission_mode, isolation, agent, failover, images, org_id, effort,
                           created_by, room_id, context, review_of, budget_id, budget_cap_micros)
         VALUES ($1, $2, $3, $4, 'queued', $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20) RETURNING {RUN_COLS}"
    ))
    .bind(id)
    .bind(task)
    .bind(&model)
    .bind(&latest.repo)
    .bind(root_id)
    .bind(&session)
    .bind(&worker)
    .bind(permission_mode.or(work_latest.permission_mode.as_deref()))
    .bind(&latest.isolation)
    .bind(agent.as_str())
    .bind(failover)
    .bind(json!([]))
    .bind(org)
    .bind(&effort)
    .bind(created_by)
    .bind(latest.room_id)
    .bind(context)
    .bind(review_of)
    .bind(budget_id)
    .bind(budget_cap_micros)
    .fetch_one(&mut **tx)
    .await?;
    let mut run = row_to_run(&row);
    run.images = attach_uploads(tx, id, images).await?;
    run.files = attach_files(tx, id, files).await?;
    let mut payload = json!({"status": "queued", "task": task, "resumes": session});
    if busy {
        payload["after"] = json!(latest.id);
    }
    if agent != work_latest.agent {
        payload["switched_from"] = json!(work_latest.agent);
    }
    if let Some(work_id) = review_of {
        payload["review_of"] = json!(work_id);
    }
    let ev = append_event_locked(tx, id, "status", &payload).await?;
    // Writing in an archived or snoozed thread brings it back; automatic/manual reviews leave those alone.
    if review_of.is_none() {
        sqlx::query("UPDATE runs SET archived_at = NULL, snoozed_until = NULL, snoozed_at = NULL WHERE id = $1")
            .bind(root_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(FollowUpOutcome::Created(Box::new(run), ev))
}

/// The model a switch to `agent` uses when none is given (the web's default too).
pub fn default_model(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "sonnet",
        Agent::Codex | Agent::Opencode | Agent::Antigravity => "",
    }
}

/// Whether a machine can run `agent`. Workers from before multi-agent support report no agents and run Claude Code.
pub async fn worker_has_agent(pool: &PgPool, org: Uuid, worker: &str, agent: Agent) -> sqlx::Result<bool> {
    let caps = sqlx::query("SELECT capabilities FROM workers WHERE id = $1 AND org_id = $2").bind(worker).bind(org).fetch_optional(pool).await?;
    let caps: Option<Capabilities> = caps.and_then(|r| serde_json::from_value(r.get::<Value, _>("capabilities")).ok());
    Ok(caps.is_some_and(|c| {
        let a = c.agents.runnable();
        a.contains(&agent) || (a.is_empty() && agent == Agent::Claude)
    }))
}

async fn worker_has_agent_tx(tx: &mut Transaction<'_, Postgres>, org: Uuid, worker: &str, agent: Agent) -> sqlx::Result<bool> {
    let caps = sqlx::query("SELECT capabilities FROM workers WHERE id = $1 AND org_id = $2").bind(worker).bind(org).fetch_optional(&mut **tx).await?;
    let caps: Option<Capabilities> = caps.and_then(|r| serde_json::from_value(r.get::<Value, _>("capabilities")).ok());
    Ok(caps.is_some_and(|c| {
        let a = c.agents.runnable();
        a.contains(&agent) || (a.is_empty() && agent == Agent::Claude)
    }))
}

pub enum RestoreOutcome {
    Created(Run, RunEvent),
    NotFound,
    /// The thread's latest run is still queued or running.
    Busy(Run),
    /// The thread works in the checkout itself; restoring would overwrite the developer's files.
    InPlace,
    /// The run has no snapshot (it never started, or its worker predates snapshots).
    NoCheckpoint,
}

/// Queue a restore run that puts the thread's worktree back to how it was
/// before `run_id` started. It runs on the machine holding the snapshot and
/// keeps the thread's session, so the next message continues the conversation.
pub async fn create_restore(pool: &PgPool, org: Uuid, run_id: Uuid, created_by: Option<Uuid>) -> sqlx::Result<RestoreOutcome> {
    let Some(target) = get_run(pool, org, run_id).await? else {
        return Ok(RestoreOutcome::NotFound);
    };
    let root_id = target.parent_id.unwrap_or(target.id);
    let thread = thread_runs(pool, org, root_id).await?;
    let Some(latest) = thread.last().cloned() else {
        return Ok(RestoreOutcome::NotFound);
    };
    if !latest.status.is_terminal() {
        return Ok(RestoreOutcome::Busy(latest));
    }
    if target.isolation != "worktree" {
        return Ok(RestoreOutcome::InPlace);
    }
    let before = snapshot_commit(pool, run_id, "before").await?;
    let (Some(before), Some(worker)) = (before, target.worker_id.clone()) else {
        return Ok(RestoreOutcome::NoCheckpoint);
    };
    let session = session_for(&thread, latest.agent, None);
    let quoted: String = target.task.chars().take(80).collect();
    let task = format!("Restore the files to before “{quoted}{}”", if target.task.chars().count() > 80 { "…" } else { "" });
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    let row = sqlx::query(&format!(
        "INSERT INTO runs (id, task, model, repo, status, parent_id, session_id, pinned_worker_id, permission_mode, isolation, agent, kind, restore_to, org_id,
                           created_by, room_id)
         VALUES ($1, $2, $3, $4, 'queued', $5, $6, $7, $8, 'worktree', $9, 'restore', $10, $11, $12, $13) RETURNING {RUN_COLS}"
    ))
    .bind(id)
    .bind(&task)
    .bind(&latest.model)
    .bind(&latest.repo)
    .bind(root_id)
    .bind(&session)
    .bind(&worker)
    .bind(&latest.permission_mode)
    .bind(latest.agent.as_str())
    .bind(&before)
    .bind(org)
    .bind(created_by)
    .bind(latest.room_id)
    .fetch_one(&mut *tx)
    .await?;
    let run = row_to_run(&row);
    let ev = append_event_locked(&mut tx, id, "status", &json!({"status": "queued", "task": task, "restores": run_id})).await?;
    tx.commit().await?;
    Ok(RestoreOutcome::Created(run, ev))
}

pub enum PrOutcome {
    Created(Run, RunEvent),
    NotFound,
    /// The thread is still queued or running.
    Busy(Run),
    /// The thread ran in the checkout itself, so it has no branch of its own.
    InPlace,
    /// No machine has run it yet.
    NoMachine,
    /// What was asked needs a newer Sidefleet on this machine.
    TooOld(String),
    /// The thread has no open pull request (to merge).
    NoOpenPr,
}

/// What the page can ask of a new `pr` run, beyond pushing everything.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct PrOptions {
    pub title: Option<String>,
    pub body: Option<String>,
    /// Have the agent write the title and description; by default, when no title is given.
    pub write: Option<bool>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Queue a `pr` run on the machine with the thread's worktree: it commits what is
/// left (but files `opts` leaves out), pushes the branch and opens (or updates) the
/// thread's pull request. Machines too old for the options get the legacy context,
/// unless the options can't be done without them.
pub async fn create_pr_run(pool: &PgPool, org: Uuid, run_id: Uuid, created_by: Option<Uuid>, opts: &PrOptions) -> sqlx::Result<PrOutcome> {
    thread_branch_run(pool, org, run_id, "pr", created_by, |root, thread, caps| {
        let task = if root.pr.as_ref().is_some_and(|p| p.state == "open") { "Update the pull request" } else { "Open a pull request" };
        let first_line = Some(root.topic()).filter(|t| !t.is_empty()).unwrap_or("Changes from Sidefleet");
        let title: String = first_line.chars().take(72).collect();
        let title = if first_line.chars().count() > 72 { format!("{}…", title.trim_end()) } else { title };
        let body: String = root.task.chars().take(4000).collect();
        let given = |s: &Option<String>| s.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        let req = PrRequest {
            title: given(&opts.title),
            body: given(&opts.body),
            write: opts.write.unwrap_or(given(&opts.title).is_none()),
            draft: opts.draft,
            exclude: opts.exclude.clone(),
            fallback_title: title,
            fallback_body: format!("{body}\n\nOpened from Sidefleet."),
            messages: thread
                .iter()
                .filter(|r| r.kind == "agent" && r.review_of.is_none())
                .map(|r| r.task.chars().take(4000).collect())
                .collect(),
        };
        if caps.is_some_and(|c| c.can_manage_prs) {
            return Ok((task.to_string(), serde_json::to_string(&req).unwrap_or_default()));
        }
        if req.draft || !req.exclude.is_empty() {
            return Err("leave files out or open a draft");
        }
        Ok((task.to_string(), req.legacy_context()))
    })
    .await
}

/// Queue a `merge` run on the machine with the thread's worktree: it merges the
/// thread's open pull request on GitHub with `method` (`squash`, `merge` or `rebase`).
pub async fn create_merge_run(pool: &PgPool, org: Uuid, run_id: Uuid, created_by: Option<Uuid>, method: &str) -> sqlx::Result<PrOutcome> {
    thread_branch_run(pool, org, run_id, "merge", created_by, |root, _, caps| {
        let Some(pr) = root.pr.as_ref().filter(|p| p.state == "open") else { return Err("") };
        if !caps.is_some_and(|c| c.can_manage_prs) {
            return Err("merge pull requests");
        }
        let how = match method { "squash" => "Squash and merge", "rebase" => "Rebase and merge", _ => "Merge" };
        let req = MergeRequest { method: method.to_string(), url: pr.url.clone() };
        Ok((format!("{how} pull request #{}", pr.number), serde_json::to_string(&req).unwrap_or_default()))
    })
    .await
}

/// Queue an `integrate` run on the machine with the thread's worktree: it merges
/// the thread's branch into `room_branch` and pushes that.
pub async fn create_integrate_run(pool: &PgPool, org: Uuid, run_id: Uuid, created_by: Option<Uuid>, room_branch: &str) -> sqlx::Result<PrOutcome> {
    // The task text names the merge commit on the room branch ("Room: <first line>").
    thread_branch_run(pool, org, run_id, "integrate", created_by, |root, _, _| {
        let first: String = Some(root.topic()).filter(|t| !t.is_empty()).unwrap_or("a task").chars().take(72).collect();
        Ok((format!("Add to the room: {first}"), room_branch.to_string()))
    })
    .await
}

/// A run that works on a finished thread's branch on the machine that has it
/// (`pr`, `merge`, `integrate`). `make` gives its task text and context from the root,
/// the thread and the machine's capabilities, or says what the machine is too old to
/// do (empty: the thread has no open pull request).
async fn thread_branch_run(
    pool: &PgPool,
    org: Uuid,
    run_id: Uuid,
    kind: &str,
    created_by: Option<Uuid>,
    make: impl FnOnce(&Run, &[Run], Option<&Capabilities>) -> Result<(String, String), &'static str>,
) -> sqlx::Result<PrOutcome> {
    let Some(target) = get_run(pool, org, run_id).await? else {
        return Ok(PrOutcome::NotFound);
    };
    let root_id = target.parent_id.unwrap_or(target.id);
    let thread = thread_runs(pool, org, root_id).await?;
    let (Some(root), Some(latest)) = (thread.first().cloned(), thread.last().cloned()) else {
        return Ok(PrOutcome::NotFound);
    };
    if !latest.status.is_terminal() {
        return Ok(PrOutcome::Busy(latest));
    }
    if root.isolation != "worktree" {
        return Ok(PrOutcome::InPlace);
    }
    let worker = match thread.iter().rev().find_map(|r| r.worker_id.clone()) {
        Some(w) => w,
        // It ran, but its machine was forgotten (removed, or moved by an older control plane):
        // the creator's one machine here with the repo is where its worktree is.
        None if thread.iter().any(|r| r.started_at.is_some()) => match creators_only_machine(pool, org, root.created_by, &root.repo).await? {
            Some(w) => w,
            None => return Ok(PrOutcome::NoMachine),
        },
        None => return Ok(PrOutcome::NoMachine),
    };
    let caps = worker_caps(pool, org, &worker).await?.map(|(_, c)| c);
    let (task, context) = match make(&root, &thread, caps.as_ref()) {
        Ok(made) => made,
        Err("") => return Ok(PrOutcome::NoOpenPr),
        Err(what) => return Ok(PrOutcome::TooOld(format!("update Sidefleet on {worker} to {what} from here"))),
    };
    let session = session_for(&thread, latest.agent, None);
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    let row = sqlx::query(&format!(
        "INSERT INTO runs (id, task, model, repo, status, parent_id, session_id, pinned_worker_id, permission_mode, isolation, agent, kind, context, org_id,
                           created_by, room_id)
         VALUES ($1, $2, $3, $4, 'queued', $5, $6, $7, $8, 'worktree', $9, $10, $11, $12, $13, $14) RETURNING {RUN_COLS}"
    ))
    .bind(id)
    .bind(&task)
    .bind(&latest.model)
    .bind(&latest.repo)
    .bind(root_id)
    .bind(&session)
    .bind(&worker)
    .bind(&latest.permission_mode)
    .bind(latest.agent.as_str())
    .bind(kind)
    .bind(&context)
    .bind(org)
    .bind(created_by)
    .bind(root.room_id)
    .fetch_one(&mut *tx)
    .await?;
    let run = row_to_run(&row);
    let ev = append_event_locked(&mut tx, id, "status", &json!({"status": "queued", "task": task})).await?;
    tx.commit().await?;
    Ok(PrOutcome::Created(run, ev))
}

/// The id of `user`'s machine in `org` that has `repo`, if they have exactly one.
async fn creators_only_machine(pool: &PgPool, org: Uuid, user: Option<Uuid>, repo: &str) -> sqlx::Result<Option<String>> {
    let Some(user) = user else { return Ok(None) };
    let rows = sqlx::query(
        "SELECT w.id FROM workers w WHERE w.org_id = $1 AND w.owner_id = $2
           AND EXISTS (SELECT 1 FROM jsonb_array_elements(w.capabilities->'repos') r
                       WHERE COALESCE(NULLIF(r->>'id', ''), r->>'name') = $3 OR r->>'name' = $3)",
    )
    .bind(org)
    .bind(user)
    .bind(repo)
    .fetch_all(pool)
    .await?;
    Ok(if rows.len() == 1 { Some(rows[0].get("id")) } else { None })
}

/// Store what a worker found out about threads' pull requests. Only threads in
/// its org; the worker that reports a pull request is the one that checks it later.
pub async fn record_prs(pool: &PgPool, org: Uuid, worker_id: &str, prs: &[PrReport]) -> sqlx::Result<()> {
    for r in prs {
        // Only threads this machine ran: another member's machine can't set the PR link on someone else's task.
        sqlx::query(
            "UPDATE runs SET pr = $3, pr_worker = $4, pr_checked_at = now() WHERE id = $1 AND org_id = $2 AND parent_id IS NULL
               AND EXISTS (SELECT 1 FROM runs t WHERE (t.id = $1 OR t.parent_id = $1) AND t.org_id = $2 AND t.worker_id = $4)",
        )
            .bind(r.thread)
            .bind(org)
            .bind(json!(r.pr))
            .bind(worker_id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Whether the Pull requests page asked `worker` to look since it last handed that out;
/// marks it handed out.
pub async fn list_prs_due(pool: &PgPool, orgs: &[Uuid], worker: &str) -> sqlx::Result<bool> {
    let rows = sqlx::query(
        "UPDATE workers SET prs_asked_at = now() WHERE id = $1 AND org_id = ANY($2)
           AND prs_wanted_at IS NOT NULL AND (prs_asked_at IS NULL OR prs_asked_at < prs_wanted_at) RETURNING 1",
    )
    .bind(worker)
    .bind(orgs)
    .fetch_all(pool)
    .await?;
    Ok(!rows.is_empty())
}

/// Keep what `worker` found for the Pull requests page.
pub async fn record_authored_prs(pool: &PgPool, orgs: &[Uuid], worker: &str, prs: &[AuthoredPr], error: Option<&str>) -> sqlx::Result<()> {
    sqlx::query("UPDATE workers SET prs = $3, prs_error = $4, prs_fetched_at = now() WHERE id = $1 AND org_id = ANY($2)")
        .bind(worker)
        .bind(orgs)
        .bind(json!(prs))
        .bind(error)
        .execute(pool)
        .await?;
    Ok(())
}

/// Ask `owner`'s machines (every machine, for the developer key) to look at their pull
/// requests again; at most twice a minute.
pub async fn want_prs(pool: &PgPool, org: Uuid, owner: Option<Uuid>) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE workers SET prs_wanted_at = now() WHERE org_id = $1 AND ($2::uuid IS NULL OR owner_id = $2)
           AND (prs_wanted_at IS NULL OR prs_wanted_at < now() - interval '20 seconds')",
    )
    .bind(org)
    .bind(owner)
    .execute(pool)
    .await?;
    Ok(())
}

/// The Pull requests page: `owner`'s machines (every machine, for the developer key), how
/// recently each looked, and the pull requests they found, newest first, one per link,
/// each with the thread that opened it if one did.
pub async fn pull_requests(pool: &PgPool, org: Uuid, owner: Option<Uuid>) -> sqlx::Result<Value> {
    let rows = sqlx::query(
        "SELECT id, display_name, prs, prs_fetched_at, prs_error, prs_wanted_at, capabilities,
                (last_heartbeat_at > now() - interval '45 seconds') AS online
           FROM workers WHERE org_id = $1 AND ($2::uuid IS NULL OR owner_id = $2) ORDER BY display_name",
    )
    .bind(org)
    .bind(owner)
    .fetch_all(pool)
    .await?;
    let mut machines = Vec::new();
    let mut by_url: std::collections::HashMap<String, (AuthoredPr, String)> = std::collections::HashMap::new();
    for r in &rows {
        let id: String = r.get("id");
        let fetched: Option<DateTime<Utc>> = r.get("prs_fetched_at");
        let wanted: Option<DateTime<Utc>> = r.get("prs_wanted_at");
        let caps: Option<Capabilities> = serde_json::from_value(r.get::<Value, _>("capabilities")).ok();
        let online: bool = r.get("online");
        let can = caps.is_some_and(|c| c.can_manage_prs);
        machines.push(json!({
            "id": id, "name": r.get::<String, _>("display_name"), "online": online, "can_list": can,
            "fetched_at": fetched, "error": r.get::<Option<String>, _>("prs_error"),
            "looking": online && can && wanted.is_some_and(|w| fetched.is_none_or(|f| f < w)),
        }));
        let prs: Vec<AuthoredPr> = r.get::<Option<Value>, _>("prs").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        for p in prs {
            let newer = by_url.get(&p.url).is_none_or(|(have, _)| p.updated_at > have.updated_at);
            if newer {
                by_url.insert(p.url.clone(), (p, id.clone()));
            }
        }
    }
    let urls: Vec<String> = by_url.keys().cloned().collect();
    let threads = sqlx::query("SELECT id, COALESCE(title, task) AS task, pr->>'url' AS url FROM runs WHERE org_id = $1 AND parent_id IS NULL AND pr->>'url' = ANY($2)")
        .bind(org)
        .bind(&urls)
        .fetch_all(pool)
        .await?;
    let thread_of: std::collections::HashMap<String, Value> = threads
        .iter()
        .map(|t| (t.get::<String, _>("url"), json!({"id": t.get::<Uuid, _>("id"), "task": t.get::<String, _>("task").chars().take(200).collect::<String>()})))
        .collect();
    let mut prs: Vec<(AuthoredPr, String)> = by_url.into_values().collect();
    prs.sort_by_key(|p| std::cmp::Reverse(p.0.updated_at));
    let prs: Vec<Value> = prs
        .into_iter()
        .map(|(p, machine)| {
            let mut v = json!(p);
            v["machine"] = json!(machine);
            v["thread"] = thread_of.get(&p.url).cloned().unwrap_or(Value::Null);
            v
        })
        .collect();
    Ok(json!({"machines": machines, "prs": prs}))
}

/// Have the thread's open pull request checked on its machine's next heartbeat. False
/// when the thread has no open pull request.
pub async fn check_pr_soon(pool: &PgPool, org: Uuid, root: Uuid) -> sqlx::Result<bool> {
    let open: Option<bool> = sqlx::query_scalar("SELECT pr->>'state' = 'open' FROM runs WHERE id = $1 AND org_id = $2 AND parent_id IS NULL")
        .bind(root)
        .bind(org)
        .fetch_optional(pool)
        .await?
        .flatten();
    if open != Some(true) {
        return Ok(false);
    }
    sqlx::query("UPDATE runs SET pr_checked_at = NULL WHERE id = $1 AND org_id = $2 AND pr_checked_at < now() - interval '30 seconds'")
        .bind(root)
        .bind(org)
        .execute(pool)
        .await?;
    Ok(true)
}

/// Open pull requests this worker opened and hasn't checked in a while (sooner while
/// checks are running); marks
/// them checked now so a failing check isn't handed out on every heartbeat.
pub async fn prs_to_check(pool: &PgPool, org: Uuid, worker_id: &str) -> sqlx::Result<Vec<PrCheck>> {
    let rows = sqlx::query(
        "UPDATE runs SET pr_checked_at = now() WHERE id IN (
             SELECT id FROM runs WHERE org_id = $1 AND pr_worker = $2 AND pr->>'state' = 'open'
               AND (pr_checked_at IS NULL OR pr_checked_at < now() - interval '3 minutes'
                    OR (COALESCE((pr->'checks'->>'pending')::int, 0) > 0 AND pr_checked_at < now() - interval '1 minute'))
             ORDER BY pr_checked_at NULLS FIRST LIMIT 20)
         RETURNING id, pr->>'url' AS url",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|r| PrCheck { thread: r.get("id"), url: r.get("url") }).collect())
}

/// The commit (`before` or `after`) in a run's latest `snapshot` event, if it looks like one.
pub(crate) async fn snapshot_commit(pool: &PgPool, run_id: Uuid, which: &str) -> sqlx::Result<Option<String>> {
    let row = sqlx::query(
        "SELECT payload FROM run_events WHERE run_id = $1 AND kind = 'snapshot' ORDER BY seq DESC LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(pool)
    .await?;
    Ok(row
        .map(|r| r.get::<Value, _>("payload"))
        .and_then(|p| p.get(which).and_then(Value::as_str).map(str::to_string))
        .filter(|c| (40..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_hexdigit())))
}

pub struct NewFork<'a> {
    pub task: &'a str,
    pub agent: Agent,
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub permission_mode: Option<&'a str>,
    /// The machine chosen to run it (validated by the route), if any.
    pub worker_id: Option<&'a str>,
    /// Bytes of transcript the task leaves room for.
    pub context_budget: usize,
    /// Who forks it: only their machines run the fork.
    pub created_by: Option<Uuid>,
    /// Resolved project review setting for the new root run.
    pub review: Option<Value>,
}

pub enum ForkOutcome {
    /// The fork, its first event, and the first event of the handoff run that sends it the files, if any.
    Created(Run, RunEvent, Option<RunEvent>),
    NotFound,
    /// The message is still queued or running.
    NotFinished(Run),
    /// The fork would run on this machine (the chosen one, or the one with the files), which doesn't have the agent.
    AgentMissing(String),
}

/// Start a new thread from `run_id`: its worktree begins with the files as they
/// were after that message (on the machine that has them), and the agent gets
/// the conversation up to it as a transcript.
pub async fn create_fork(pool: &PgPool, org: Uuid, run_id: Uuid, new: NewFork<'_>) -> sqlx::Result<ForkOutcome> {
    let Some(target) = get_run(pool, org, run_id).await? else {
        return Ok(ForkOutcome::NotFound);
    };
    if !target.status.is_terminal() {
        return Ok(ForkOutcome::NotFinished(target));
    }
    let thread = thread_runs(pool, org, target.parent_id.unwrap_or(target.id)).await?;
    // A handoff turn joins the end of this thread, carrying its session on like a `pr` run.
    let latest = thread.last().cloned().unwrap_or_else(|| target.clone());
    let latest_session = session_for(&thread, latest.agent, None);
    let upto = thread.iter().position(|r| r.id == run_id).map(|i| i + 1).unwrap_or(thread.len());
    let mut history = Vec::with_capacity(upto);
    for r in thread.into_iter().take(upto) {
        let events = events_since(pool, r.id, 0).await?;
        history.push((r, events));
    }
    let context = crate::fork::transcript(&history, new.context_budget);

    let fork_commit = snapshot_commit(pool, run_id, "after").await?;
    // The files come along only on the machine that has them; another chosen machine starts from its HEAD.
    // Someone else's machine never runs this fork (machines run only their owner's runs).
    let files_on = match target.worker_id.as_deref().filter(|_| fork_commit.is_some()) {
        Some(w) if worker_owner(pool, org, w).await? == new.created_by => Some(w),
        _ => None,
    };
    let pinned = match new.worker_id.or(files_on) {
        Some(w) => {
            if !worker_has_agent(pool, org, w, new.agent).await? {
                return Ok(ForkOutcome::AgentMissing(w.to_string()));
            }
            Some(w.to_string())
        }
        None => None,
    };
    let id = Uuid::new_v4();
    // On another of your machines, the one with the files pushes them for it first, when it can.
    let handoff = match (files_on, pinned.as_deref(), &fork_commit) {
        (Some(from), Some(to), Some(commit)) if from != to && can_hand_off(pool, org, from).await? => Some((from.to_string(), commit.clone())),
        _ => None,
    };
    let resume_from_branch = handoff.as_ref().map(|_| sidefleet_core::handoff_branch(id));
    let fork_commit = fork_commit.filter(|_| pinned.is_some() && pinned.as_deref() == files_on);

    let mut tx = pool.begin().await?;
    let row = sqlx::query(&format!(
        "INSERT INTO runs (id, task, model, repo, status, permission_mode, isolation, pinned_worker_id, agent, forked_from, fork_commit, context, org_id, effort,
                           created_by, room_id, resume_from_branch, review)
         VALUES ($1, $2, $3, $4, 'queued', $5, 'worktree', $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16) RETURNING {RUN_COLS}"
    ))
    .bind(id)
    .bind(new.task)
    .bind(new.model)
    .bind(&target.repo)
    .bind(new.permission_mode.or(target.permission_mode.as_deref()))
    .bind(&pinned)
    .bind(new.agent.as_str())
    .bind(run_id)
    .bind(&fork_commit)
    .bind(&context)
    .bind(org)
    .bind(new.effort)
    .bind(new.created_by)
    .bind(target.room_id)
    .bind(&resume_from_branch)
    .bind(&new.review)
    .fetch_one(&mut *tx)
    .await?;
    let run = row_to_run(&row);
    let ev = append_event_locked(&mut tx, id, "status", &json!({"status": "queued", "task": new.task, "forked_from": run_id})).await?;
    let handoff_ev = match handoff {
        Some((from, commit)) => Some(queue_handoff(&mut tx, org, &target, &latest, latest_session.as_deref(), &from, &commit, &run).await?),
        None => None,
    };
    tx.commit().await?;
    Ok(ForkOutcome::Created(run, ev, handoff_ev))
}

/// A fork being claimed that waited for its files: keep its branch only if its
/// handoff pushed them. A handoff that never started is called off (its machine
/// is gone), and the fork is told why the files are missing.
async fn settle_handoff(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, org: Uuid, fork: &mut Run) -> sqlx::Result<Vec<RunEvent>> {
    let handoff = sqlx::query("SELECT id, status, result FROM runs WHERE kind = 'handoff' AND context = $1 AND org_id = $2 ORDER BY created_at DESC LIMIT 1")
        .bind(fork.id.to_string())
        .bind(org)
        .fetch_optional(&mut **tx)
        .await?;
    let Some(h) = handoff else { return Ok(vec![]) };
    let status: String = h.get("status");
    if status == "succeeded" {
        return Ok(vec![]);
    }
    let mut events = Vec::new();
    let handoff_id: Uuid = h.get("id");
    let why = if status == "queued" || status == "running" {
        let reason = "the fork stopped waiting for these files and started without them";
        // Only one that hasn't started: a running push may still finish, harmlessly.
        let called_off = sqlx::query("UPDATE runs SET status = 'failed', finished_at = now(), result = $2 WHERE id = $1 AND status = 'queued'")
            .bind(handoff_id)
            .bind(json!({"error": reason}))
            .execute(&mut **tx)
            .await?
            .rows_affected();
        if called_off > 0 {
            events.push(append_event_locked(tx, handoff_id, "status", &json!({"status": "failed", "reason": reason})).await?);
        }
        "the machine with them didn't send them in time".to_string()
    } else {
        let err = h.get::<Option<Value>, _>("result").and_then(|r| r.get("error").and_then(Value::as_str).map(str::to_string));
        err.unwrap_or_else(|| format!("sending them {status}"))
    };
    sqlx::query("UPDATE runs SET resume_from_branch = NULL WHERE id = $1").bind(fork.id).execute(&mut **tx).await?;
    fork.resume_from_branch = None;
    let message = format!("The files from the thread this was forked from didn't come along: {why}. It starts from this machine's copy of the repo.");
    events.push(append_event_locked(tx, fork.id, "error", &json!({"message": message})).await?);
    Ok(events)
}

/// How long a fork waits for its files before it starts without them.
pub const HANDOFF_WAIT_SECS: i64 = 600;

/// Whether `worker` is online and can push a thread's files for a fork.
async fn can_hand_off(pool: &PgPool, org: Uuid, worker: &str) -> sqlx::Result<bool> {
    Ok(worker_caps(pool, org, worker).await?.is_some_and(|(online, c)| online && c.can_hand_off_files))
}

/// Whether `worker` is online, and what it said it can do.
async fn worker_caps(pool: &PgPool, org: Uuid, worker: &str) -> sqlx::Result<Option<(bool, Capabilities)>> {
    let row = sqlx::query(
        "SELECT (last_heartbeat_at > now() - interval '45 seconds') AS online, capabilities FROM workers WHERE id = $1 AND org_id = $2",
    )
    .bind(worker)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|r| {
        let caps: Capabilities = serde_json::from_value(r.get::<Value, _>("capabilities")).ok()?;
        Some((r.get::<bool, _>("online"), caps))
    }))
}

/// Queue a `handoff` run in `target`'s thread, on `worker` (which has its files):
/// it pushes the snapshot `commit` to `fork`'s handoff branch on `origin`. It
/// shows in that thread, since it sends the thread's files somewhere.
#[allow(clippy::too_many_arguments)]
async fn queue_handoff(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    org: Uuid,
    target: &Run,
    latest: &Run,
    session: Option<&str>,
    worker: &str,
    commit: &str,
    fork: &Run,
) -> sqlx::Result<RunEvent> {
    let root_id = target.parent_id.unwrap_or(target.id);
    let task = format!("Send the files to a fork: {}", fork.task.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(72).collect::<String>());
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO runs (id, task, model, repo, status, parent_id, session_id, pinned_worker_id, permission_mode, isolation, agent, kind, fork_commit, context,
                           org_id, created_by, room_id)
         VALUES ($1, $2, $3, $4, 'queued', $5, $6, $7, $8, 'worktree', $9, 'handoff', $10, $11, $12, $13, $14)",
    )
    .bind(id)
    .bind(&task)
    .bind(&latest.model)
    .bind(&target.repo)
    .bind(root_id)
    .bind(session)
    .bind(worker)
    .bind(&latest.permission_mode)
    .bind(latest.agent.as_str())
    .bind(commit)
    .bind(fork.id.to_string())
    .bind(org)
    .bind(fork.created_by)
    .bind(target.room_id)
    .execute(&mut **tx)
    .await?;
    append_event_locked(tx, id, "status", &json!({"status": "queued", "task": task, "fork": fork.id})).await
}

/// The user a machine belongs to (None: no such machine, or one connected with a static token).
pub async fn worker_owner(pool: &PgPool, org: Uuid, worker: &str) -> sqlx::Result<Option<Uuid>> {
    let row = sqlx::query("SELECT owner_id FROM workers WHERE id = $1 AND org_id = $2").bind(worker).bind(org).fetch_optional(pool).await?;
    Ok(row.and_then(|r| r.get("owner_id")))
}

/// Each machine's owner (id and login), by machine id.
pub async fn worker_owners(pool: &PgPool, org: Uuid) -> sqlx::Result<std::collections::HashMap<String, Option<(Uuid, String)>>> {
    let rows = sqlx::query("SELECT w.id, u.id AS owner_id, u.login FROM workers w LEFT JOIN users u ON u.id = w.owner_id WHERE w.org_id = $1")
        .bind(org)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let owner: Option<Uuid> = r.get("owner_id");
            (r.get("id"), owner.map(|o| (o, r.get("login"))))
        })
        .collect())
}

/// All runs of a thread, root first, in order.
pub async fn thread_runs(pool: &PgPool, org: Uuid, root_id: Uuid) -> sqlx::Result<Vec<Run>> {
    let rows = sqlx::query(&format!(
        "SELECT {RUN_COLS} FROM runs WHERE (id = $1 OR parent_id = $1) AND org_id = $2 ORDER BY created_at"
    ))
    .bind(root_id)
    .bind(org)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_run).collect())
}

/// Same as [`thread_runs`], inside an open transaction.
pub(crate) async fn thread_runs_tx(tx: &mut Transaction<'_, Postgres>, org: Uuid, root_id: Uuid) -> sqlx::Result<Vec<Run>> {
    let rows = sqlx::query(&format!(
        "SELECT {RUN_COLS} FROM runs WHERE (id = $1 OR parent_id = $1) AND org_id = $2 ORDER BY created_at"
    ))
    .bind(root_id)
    .bind(org)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(row_to_run).collect())
}

/// A run of `org`; runs of other orgs read as missing.
pub async fn get_run(pool: &PgPool, org: Uuid, id: Uuid) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query(&format!("SELECT {RUN_COLS} FROM runs WHERE id = $1 AND org_id = $2"))
        .bind(id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(row_to_run))
}

/// Why a queued thread waits, when a machine could run it but won't now: every online machine
/// that could run its waiting message has that agent suspended (`agent_suspended`), or has all
/// its task slots taken (`busy`, with the tasks holding them). None when one could take it now
/// (it waits its turn), or when no machine could at all (the page already says so).
pub async fn queue_block(pool: &PgPool, root: Uuid) -> sqlx::Result<Option<Value>> {
    if let Some(block) = crate::budgets::queue_block_for_budget(pool, root).await? {
        return Ok(Some(block));
    }
    let rows = sqlx::query(&format!(
        "SELECT w.id AS worker_id, w.display_name, w.slots_parallel, w.slots_active,
                a.id AS agent_id, a.name AS agent_name, a.suspended_at, a.suspended_by, a.suspend_reason, r.agent
           FROM runs r
           JOIN workers w ON {CAN_RUN}
           LEFT JOIN agents a ON a.org_id = w.org_id AND a.worker_id = w.id AND a.kind = r.agent AND a.source = 'discovered'
          WHERE r.id = (SELECT q.id FROM runs q WHERE (q.id = $1 OR q.parent_id = $1) AND q.status = 'queued' AND (q.start_at IS NULL OR q.start_at <= now())
                         ORDER BY q.created_at LIMIT 1)
          ORDER BY w.id"
    ))
    .bind(root)
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let suspended = |r: &sqlx::postgres::PgRow| r.get::<Option<DateTime<Utc>>, _>("suspended_at").is_some();
    if rows.iter().all(suspended) {
        let r = &rows[0];
        let agent = Agent::parse(r.get::<&str, _>("agent")).unwrap_or(Agent::Claude);
        return Ok(Some(json!({
            "reason": "agent_suspended",
            "agent_id": r.get::<Option<Uuid>, _>("agent_id"),
            "agent": agent.as_str(),
            "agent_name": r.get::<Option<String>, _>("agent_name"),
            "machine": r.get::<String, _>("display_name"),
            "worker_id": r.get::<String, _>("worker_id"),
            "by": r.get::<Option<String>, _>("suspended_by"),
            "why": r.get::<Option<String>, _>("suspend_reason"),
            "at": r.get::<Option<DateTime<Utc>>, _>("suspended_at"),
        })));
    }
    // Every machine that could take it is full (one that doesn't report its slots never is).
    let full = |r: &&sqlx::postgres::PgRow| {
        let (p, a) = (r.get::<Option<i32>, _>("slots_parallel"), r.get::<Option<i32>, _>("slots_active"));
        matches!((p, a), (Some(p), Some(a)) if p > 0 && a >= p)
    };
    let open: Vec<_> = rows.iter().filter(|r| !suspended(r)).collect();
    if !open.iter().all(full) {
        return Ok(None);
    }
    let r = open[0];
    let worker: String = r.get("worker_id");
    let holders = sqlx::query(
        "SELECT COALESCE(l.parent_id, l.id) AS task_id, COALESCE(root.title, root.task, l.title, l.task) AS title,
                EXISTS (SELECT 1 FROM approvals p WHERE p.run_id = l.id AND p.status = 'pending' AND p.expires_at > now()) AS waiting_on_you
           FROM runs l LEFT JOIN runs root ON root.id = l.parent_id
          WHERE l.worker_id = $1 AND l.status = 'running' AND l.org_id = (SELECT org_id FROM runs WHERE id = $2)
          ORDER BY waiting_on_you DESC, l.started_at",
    )
    .bind(&worker)
    .bind(root)
    .fetch_all(pool)
    .await?;
    Ok(Some(json!({
        "reason": "busy",
        "machine": r.get::<String, _>("display_name"),
        "worker_id": worker,
        "busy": r.get::<Option<i32>, _>("slots_active"),
        "slots": r.get::<Option<i32>, _>("slots_parallel"),
        "machines": open.len(),
        "holders": holders.iter().map(|h| json!({
            "task_id": h.get::<Uuid, _>("task_id"),
            "title": sidefleet_core::first_line(h.get("title")).chars().take(120).collect::<String>(),
            "waiting_on_you": h.get::<bool, _>("waiting_on_you"),
        })).collect::<Vec<_>>(),
    })))
}

/// Root runs (threads), pinned ones first (so the limit never drops them), then newest activity first, with thread status (the running
/// message if any, else the latest), follow-up count, and what that message runs with.
pub async fn list_runs(pool: &PgPool, org: Uuid, limit: i64, archived: bool) -> sqlx::Result<Vec<RunSummary>> {
    let cols = RUN_COLS.split(", ").map(|c| format!("r.{c}")).collect::<Vec<_>>().join(", ");
    let rows = sqlx::query(&format!(
        "SELECT {cols},
                (SELECT count(*) FROM runs f WHERE f.parent_id = r.id AND f.kind <> 'handoff') AS follow_ups,
                (SELECT l.status FROM runs l WHERE l.id = r.id OR l.parent_id = r.id ORDER BY (l.status = 'running') DESC, l.created_at DESC LIMIT 1) AS thread_status,
                (SELECT max(greatest(l.created_at, coalesce(l.finished_at, l.created_at))) FROM runs l WHERE l.id = r.id OR l.parent_id = r.id) AS last_activity_at,
                (SELECT count(*) FROM approvals a JOIN runs l ON l.id = a.run_id
                 WHERE (l.id = r.id OR l.parent_id = r.id) AND l.status = 'running' AND a.status = 'pending') AS pending_approvals,
                coalesce(latest.agent, r.agent) AS latest_agent,
                coalesce(latest.model, r.model) AS latest_model,
                latest.effort AS latest_effort,
                (SELECT l.worker_id FROM runs l WHERE (l.id = r.id OR l.parent_id = r.id) AND l.worker_id IS NOT NULL ORDER BY l.created_at DESC LIMIT 1) AS latest_worker_id,
                rev.status AS rev_status,
                rev.agent AS rev_agent,
                rev.verdict AS rev_verdict,
                rev.created_at AS rev_at,
                rev.review_of AS rev_review_of
         FROM runs r
         LEFT JOIN LATERAL (
             SELECT l.agent, l.model, l.effort FROM runs l
             WHERE (l.id = r.id OR l.parent_id = r.id) AND l.kind = 'agent'
             ORDER BY (l.status = 'running') DESC, l.created_at DESC LIMIT 1
         ) latest ON true
         LEFT JOIN LATERAL (
             SELECT rv.status, rv.agent, rv.verdict, rv.created_at, rv.review_of FROM runs rv
             WHERE rv.parent_id = r.id AND rv.review_of IS NOT NULL
             ORDER BY rv.created_at DESC LIMIT 1
         ) rev ON true
         WHERE r.parent_id IS NULL AND r.org_id = $3 AND (r.archived_at IS NOT NULL) = $2
         ORDER BY (r.pinned_at IS NOT NULL) DESC, last_activity_at DESC LIMIT $1"
    ))
    .bind(limit)
    .bind(archived)
    .bind(org)
    .fetch_all(pool)
    .await?;
    // Look up latest `review_skipped` only for the returned page of threads, backed by
    // the `run_events_review_skipped` partial index.
    let root_ids: Vec<Uuid> = rows.iter().map(|r| r.get("id")).collect();
    let skips: std::collections::HashMap<Uuid, DateTime<Utc>> = if root_ids.is_empty() {
        Default::default()
    } else {
        sqlx::query(
            "SELECT DISTINCT ON (root_id) COALESCE(w.parent_id, w.id) AS root_id, e.at
               FROM run_events e JOIN runs w ON w.id = e.run_id
              WHERE (w.id = ANY($1) OR w.parent_id = ANY($1))
                AND w.review_of IS NULL AND e.kind = 'review_skipped'
              ORDER BY root_id, e.at DESC, e.seq DESC",
        )
        .bind(&root_ids)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|r| (r.get("root_id"), r.get("at")))
        .collect()
    };
    // Check which reviewed work runs have a newer work run in the same thread (post-LIMIT).
    let reviewed_ids: Vec<Uuid> = rows
        .iter()
        .filter_map(|r| r.get::<Option<Uuid>, _>("rev_review_of"))
        .collect();
    let stale_reviews: std::collections::HashSet<Uuid> = if reviewed_ids.is_empty() {
        Default::default()
    } else {
        sqlx::query(
            "SELECT w.id
               FROM runs w
              WHERE w.id = ANY($1)
                AND EXISTS (
                    SELECT 1 FROM runs n
                     WHERE n.parent_id = COALESCE(w.parent_id, w.id)
                       AND n.kind = 'agent' AND n.review_of IS NULL
                       AND n.created_at > w.created_at
                )",
        )
        .bind(&reviewed_ids)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|r| r.get("id"))
        .collect()
    };
    let mut out: Vec<RunSummary> = rows
        .iter()
        .map(|r| {
            let ts: String = r.get("thread_status");
            let mut run = row_to_run(r);
            // The fork transcript is for the agent; the list doesn't need it.
            run.context = None;
            // Move the root's setting into RunSummary.review so flattened Run doesn't emit a duplicate key.
            let setting = run.review.take();
            let rev_status: Option<String> = r.get("rev_status");
            let rev_agent: Option<String> = r.get("rev_agent");
            let rev_verdict: Option<Value> = r.get("rev_verdict");
            let rev_at: Option<DateTime<Utc>> = r.get("rev_at");
            let rev_review_of: Option<Uuid> = r.get("rev_review_of");
            let skip_at = skips.get(&run.id).copied();
            let rev_stale = rev_review_of.is_some_and(|id| stale_reviews.contains(&id));
            let review = match (rev_status.as_deref(), rev_at, skip_at) {
                (Some(_), Some(ra), Some(sa)) if sa > ra => Some(json!({
                    "setting": setting,
                    "state": "skipped",
                    "agent": Value::Null,
                    "verdict": Value::Null,
                    "review_of": Value::Null,
                    "stale": false,
                })),
                (Some(st), _, _) => {
                    let state = match st {
                        "running" => "running",
                        "queued" => "queued",
                        "succeeded" => "done",
                        _ => "failed",
                    };
                    Some(json!({
                        "setting": setting,
                        "state": state,
                        "agent": rev_agent,
                        "verdict": rev_verdict,
                        "review_of": rev_review_of,
                        "stale": rev_stale,
                    }))
                }
                (None, _, Some(_)) => Some(json!({
                    "setting": setting,
                    "state": "skipped",
                    "agent": Value::Null,
                    "verdict": Value::Null,
                    "review_of": Value::Null,
                    "stale": false,
                })),
                (None, _, None) => setting.map(|s| {
                    json!({
                        "setting": s,
                        "state": Value::Null,
                        "agent": Value::Null,
                        "verdict": Value::Null,
                        "review_of": Value::Null,
                        "stale": false,
                    })
                }),
            };
            RunSummary {
                run,
                follow_ups: r.get("follow_ups"),
                thread_status: RunStatus::parse(&ts).unwrap_or(RunStatus::Failed),
                last_activity_at: r.get("last_activity_at"),
                pending_approvals: r.get("pending_approvals"),
                latest_agent: Agent::parse(r.get::<&str, _>("latest_agent")).unwrap_or(Agent::Claude),
                latest_model: r.get("latest_model"),
                latest_effort: r.get("latest_effort"),
                latest_worker_id: r.get("latest_worker_id"),
                blocked: None,
                review,
            }
        })
        .collect();
    // A queued thread only a suspended agent could run says so.
    for s in out.iter_mut().filter(|s| s.thread_status == RunStatus::Queued) {
        s.blocked = queue_block(pool, s.run.id).await?;
    }
    Ok(out)
}

pub async fn events_since(pool: &PgPool, run_id: Uuid, from_seq: i64) -> sqlx::Result<Vec<RunEvent>> {
    let rows = sqlx::query(
        "SELECT run_id, seq, kind, payload, at FROM run_events
         WHERE run_id = $1 AND seq >= $2 ORDER BY seq",
    )
    .bind(run_id)
    .bind(from_seq)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_event).collect())
}

/// All stored events of every run in a thread, oldest run first and in sequence order.
pub async fn thread_events(pool: &PgPool, org: Uuid, root_id: Uuid) -> sqlx::Result<Vec<RunEvent>> {
    let rows = sqlx::query(
        "SELECT e.run_id, e.seq, e.kind, e.payload, e.at
         FROM run_events e
         JOIN runs r ON r.id = e.run_id
         WHERE (r.id = $1 OR r.parent_id = $1) AND r.org_id = $2
         ORDER BY r.created_at, e.run_id, e.seq",
    )
    .bind(root_id)
    .bind(org)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_event).collect())
}

/// Append worker-reported events. Returns the stored events and the current
/// control state. Events are only accepted while the run is `running` and
/// owned by `worker_id`.
pub enum AppendOutcome {
    Appended(Vec<RunEvent>, Run),
    NotFound,
    NotOwner,
    NotRunning(Run),
}

pub async fn append_events(
    pool: &PgPool,
    org: Uuid,
    run_id: Uuid,
    worker_id: &str,
    events: &[sidefleet_core::NewEvent],
) -> sqlx::Result<AppendOutcome> {
    let mut tx = pool.begin().await?;
    let Some(run) = lock_run(&mut tx, Some(org), run_id).await? else {
        return Ok(AppendOutcome::NotFound);
    };
    if run.worker_id.as_deref() != Some(worker_id) {
        return Ok(AppendOutcome::NotOwner);
    }
    if run.status != RunStatus::Running {
        return Ok(AppendOutcome::NotRunning(run));
    }
    let mut stored = Vec::with_capacity(events.len());
    let mut session: Option<String> = None;
    let mut title: Option<String> = None;
    for e in events {
        // Images skip redaction (it would only mangle base64) and go to their own table, as do pages.
        let mut payload = e.payload.clone();
        let images = payload.as_object_mut().and_then(|o| o.remove("images"));
        let page = payload.as_object_mut().and_then(|o| o.remove("page"));
        let mut payload = sidefleet_core::redact::redact_json(&payload);
        if let Some(r) = match &page {
            Some(p) => store_page(&mut tx, run_id, p).await?,
            None => None,
        } {
            payload["page"] = r;
        }
        if let Some(Value::Array(images)) = images {
            let mut refs = Vec::new();
            for img in images.iter().take(MAX_IMAGES_PER_EVENT) {
                if let Some(r) = store_image(&mut tx, run_id, img).await? {
                    refs.push(r);
                }
            }
            if !refs.is_empty() {
                payload["images"] = Value::Array(refs);
            }
        }
        if matches!(e.kind.as_str(), "agent_init" | "result") {
            if let Some(sid) = payload.get("session_id").and_then(Value::as_str) {
                session = Some(sid.to_string());
            }
        }
        // The thread's topic: kept on its root, and only what is kept goes to the page.
        // One someone gave it while the agent was writing this stays.
        if e.kind == sidefleet_core::TITLE_EVENT {
            let topic = payload["title"].as_str().and_then(sidefleet_core::clean_title);
            let (Some(topic), None, None) = (topic, run.parent_id, &run.title) else { continue };
            payload = json!({"title": topic});
            title = Some(topic);
        }
        stored.push(append_event_locked(&mut tx, run_id, &e.kind, &payload).await?);
    }
    if let Some(title) = title {
        sqlx::query("UPDATE runs SET title = $2 WHERE id = $1").bind(run_id).bind(title).execute(&mut *tx).await?;
    }
    if let Some(sid) = session {
        sqlx::query("UPDATE runs SET session_id = $2 WHERE id = $1")
            .bind(run_id)
            .bind(sid)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(AppendOutcome::Appended(stored, run))
}

pub const MAX_IMAGES_PER_EVENT: usize = 8;
/// Decoded size limit for one image.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Raster formats only: an SVG served from this origin could run script.
pub const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Store one `{media_type, data}` (base64) image and return the reference that
/// replaces it in the event: `{id, media_type, bytes}`. Unusable images are dropped.
async fn store_image(tx: &mut Transaction<'_, Postgres>, run_id: Uuid, img: &Value) -> sqlx::Result<Option<Value>> {
    use base64::Engine;
    let media_type = img.get("media_type").and_then(Value::as_str).unwrap_or("");
    let data = img.get("data").and_then(Value::as_str).unwrap_or("");
    if !IMAGE_TYPES.contains(&media_type) || data.len() > MAX_IMAGE_BYTES / 3 * 4 + 4 {
        tracing::warn!(%run_id, media_type, len = data.len(), "image dropped: unsupported type or too large");
        return Ok(None);
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
        tracing::warn!(%run_id, "image dropped: not valid base64");
        return Ok(None);
    };
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO run_images (id, run_id, media_type, data) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(run_id)
        .bind(media_type)
        .bind(&bytes)
        .execute(&mut **tx)
        .await?;
    Ok(Some(json!({"id": id, "media_type": media_type, "bytes": bytes.len()})))
}

/// Store one `{title, html}` page an agent showed and return the reference that
/// replaces it in the event: `{id, title, bytes}`. Secrets in it are redacted like
/// any other output. A page that is too big or not text is dropped.
async fn store_page(tx: &mut Transaction<'_, Postgres>, run_id: Uuid, page: &Value) -> sqlx::Result<Option<Value>> {
    let (Some(html), Some(title)) = (page.get("html").and_then(Value::as_str), page.get("title").and_then(Value::as_str)) else {
        tracing::warn!(%run_id, "page dropped: no html or title");
        return Ok(None);
    };
    if html.len() > sidefleet_core::MAX_PAGE_BYTES {
        tracing::warn!(%run_id, len = html.len(), "page dropped: too large");
        return Ok(None);
    }
    let html = sidefleet_core::redact(html);
    let title = sidefleet_core::page::page_title(Some(&sidefleet_core::redact(title)), "page.html");
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO run_pages (id, run_id, title, html) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(run_id)
        .bind(&title)
        .bind(&html)
        .execute(&mut **tx)
        .await?;
    Ok(Some(json!({"id": id, "title": title, "bytes": html.len()})))
}

/// A page's HTML, if its run belongs to `org`.
pub async fn get_page(pool: &PgPool, org: Uuid, id: Uuid) -> sqlx::Result<Option<String>> {
    let row = sqlx::query("SELECT p.html FROM run_pages p JOIN runs r ON r.id = p.run_id WHERE p.id = $1 AND r.org_id = $2")
        .bind(id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.get("html")))
}

/// Store the images attached to a just-inserted message (validated by the route) and list them on it.
async fn attach_uploads(tx: &mut Transaction<'_, Postgres>, run_id: Uuid, images: &[ImageUpload]) -> sqlx::Result<Vec<ImageRef>> {
    let mut refs = Vec::with_capacity(images.len());
    for img in images {
        if let Some(r) = store_image(tx, run_id, &json!(img)).await? {
            refs.push(serde_json::from_value(r).expect("store_image returns an image reference"));
        }
    }
    if !refs.is_empty() {
        sqlx::query("UPDATE runs SET images = $2 WHERE id = $1").bind(run_id).bind(json!(refs)).execute(&mut **tx).await?;
    }
    Ok(refs)
}

/// An image's media type and bytes, if its run belongs to `org`.
pub async fn get_image(pool: &PgPool, org: Uuid, id: Uuid) -> sqlx::Result<Option<(String, Vec<u8>)>> {
    let row = sqlx::query("SELECT i.media_type, i.data FROM run_images i JOIN runs r ON r.id = i.run_id WHERE i.id = $1 AND r.org_id = $2")
        .bind(id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| (r.get("media_type"), r.get("data"))))
}

/// Decoded size limit for one attached file.
pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;

/// The name an attached file is saved under: its last path part, without control
/// characters or a leading dot, at most 120 characters. `file` when nothing is left.
pub fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let kept: String = base.chars().filter(|c| !c.is_control()).collect();
    let kept = kept.trim().trim_start_matches('.').trim();
    let kept: String = kept.chars().take(120).collect();
    if kept.is_empty() { "file".into() } else { kept }
}

/// Store the files attached to a just-inserted message (validated by the route) and list them on it.
async fn attach_files(tx: &mut Transaction<'_, Postgres>, run_id: Uuid, files: &[FileUpload]) -> sqlx::Result<Vec<FileRef>> {
    use base64::Engine;
    let mut refs = Vec::with_capacity(files.len());
    for f in files {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&f.data) else {
            tracing::warn!(%run_id, "file dropped: not valid base64");
            continue;
        };
        let id = Uuid::new_v4();
        let name = clean_file_name(&f.name);
        let media_type = if f.media_type.trim().is_empty() { "application/octet-stream" } else { f.media_type.trim() };
        sqlx::query("INSERT INTO run_files (id, run_id, name, media_type, data) VALUES ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(run_id)
            .bind(&name)
            .bind(media_type)
            .bind(&bytes)
            .execute(&mut **tx)
            .await?;
        refs.push(FileRef { id, name, media_type: media_type.to_string(), bytes: bytes.len() });
    }
    if !refs.is_empty() {
        sqlx::query("UPDATE runs SET files = $2 WHERE id = $1").bind(run_id).bind(json!(refs)).execute(&mut **tx).await?;
    }
    Ok(refs)
}

/// An attached file's name and bytes, if its run belongs to `org`.
pub async fn get_file(pool: &PgPool, org: Uuid, id: Uuid) -> sqlx::Result<Option<(String, Vec<u8>)>> {
    let row = sqlx::query("SELECT f.name, f.data FROM run_files f JOIN runs r ON r.id = f.run_id WHERE f.id = $1 AND r.org_id = $2")
        .bind(id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| (r.get("name"), r.get("data"))))
}

/// Request a stop. A queued run becomes `stopped` immediately; a running run
/// gets `stop_requested` set for the worker to act on. Returns the run and any
/// status event to broadcast.
pub async fn request_stop(pool: &PgPool, org: Uuid, run_id: Uuid) -> sqlx::Result<Option<(Run, Option<RunEvent>)>> {
    let mut tx = pool.begin().await?;
    let Some(run) = lock_run(&mut tx, Some(org), run_id).await? else {
        return Ok(None);
    };
    let out = match run.status {
        RunStatus::Queued => {
            let row = sqlx::query(&format!(
                "UPDATE runs SET status = 'stopped', stop_requested = true, finished_at = now(),
                 result = $2 WHERE id = $1 RETURNING {RUN_COLS}"
            ))
            .bind(run_id)
            .bind(json!({"reason": "stopped before a worker claimed it"}))
            .fetch_one(&mut *tx)
            .await?;
            let ev =
                append_event_locked(&mut tx, run_id, "status", &status_payload(RunStatus::Stopped))
                    .await?;
            (row_to_run(&row), Some(ev))
        }
        RunStatus::Running => {
            // If nobody can act on the stop (worker offline or gone), finish it here.
            let worker_online: bool = match &run.worker_id {
                Some(w) => sqlx::query("SELECT (last_heartbeat_at > now() - interval '45 seconds') AS online FROM workers WHERE id = $1 AND org_id = $2")
                    .bind(w)
                    .bind(org)
                    .fetch_optional(&mut *tx)
                    .await?
                    .map(|r| r.get::<bool, _>("online"))
                    .unwrap_or(false),
                None => false,
            };
            if !worker_online {
                let row = sqlx::query(&format!(
                    "UPDATE runs SET status = 'stopped', stop_requested = true, finished_at = now(), result = $2
                     WHERE id = $1 RETURNING {RUN_COLS}"
                ))
                .bind(run_id)
                .bind(json!({"reason": "stopped; the worker was offline"}))
                .fetch_one(&mut *tx)
                .await?;
                crate::approvals::cancel_pending(&mut tx, run_id).await?;
                let ev = append_event_locked(&mut tx, run_id, "status", &json!({"status": "stopped", "reason": "worker offline"})).await?;
                tx.commit().await?;
                if let Some(budget_id) = run.budget_id {
                    crate::budgets::maybe_complete_budget_best_effort(pool, budget_id).await;
                }
                return Ok(Some((row_to_run(&row), Some(ev))));
            }
            let row = sqlx::query(&format!(
                "UPDATE runs SET stop_requested = true, stop_requested_at = COALESCE(stop_requested_at, now()) WHERE id = $1 RETURNING {RUN_COLS}"
            ))
            .bind(run_id)
            .fetch_one(&mut *tx)
            .await?;
            let ev = if !run.stop_requested {
                Some(append_event_locked(&mut tx, run_id, "stop_requested", &json!({})).await?)
            } else {
                None
            };
            (row_to_run(&row), ev)
        }
        _ => (run, None),
    };
    tx.commit().await?;
    if out.0.status == RunStatus::Stopped {
        if let Some(budget_id) = out.0.budget_id {
            crate::budgets::maybe_complete_budget_best_effort(pool, budget_id).await;
        }
    }
    Ok(Some(out))
}

/// SQL condition: worker `w` could run queued run `r` now. It is online, has
/// the repo (by identity or path name) and the agent, has not hit that agent's
/// usage limit, and is not the machine that lost the run (failover). Workers from before multi-agent support report no
/// agents and run Claude Code. Only machines of the run's own org count.
const CAN_RUN: &str = "w.org_id = r.org_id
      AND w.owner_id IS NOT DISTINCT FROM r.created_by
      AND w.last_heartbeat_at > now() - interval '45 seconds'
      AND NOT (w.id = ANY(r.excluded_worker_ids))
      AND EXISTS (SELECT 1 FROM jsonb_array_elements(COALESCE(w.capabilities->'repos', '[]'::jsonb)) AS info(repo)
                  WHERE info.repo->>'name' = r.repo OR info.repo->>'id' = r.repo)
      AND (w.capabilities->'agents' ? r.agent
           OR (r.agent = 'claude' AND COALESCE(w.capabilities->'agents', '{}'::jsonb) - 'ollama' = '{}'::jsonb))
      AND NOT EXISTS (SELECT 1 FROM worker_limits l WHERE l.org_id = w.org_id AND l.worker_id = w.id AND l.agent = r.agent AND l.until > now())
      AND NOT (COALESCE(w.capabilities->'signed_out', '[]'::jsonb) @> jsonb_build_array(jsonb_build_object('agent', r.agent)))";

/// How long a new run waits for the least busy machine before any machine that
/// can run it may take it (that machine may have the repo busy, or be slow to poll).
const LEAST_BUSY_GRACE_SECS: i64 = 10;

/// What a claim produced: the run to execute, plus queued messages that were
/// failed on the way (a machine too old to start a session with a transcript).
pub struct Claimed {
    pub run: Option<(Run, RunEvent)>,
    /// Events to publish besides the claim: messages failed on the way, a handoff given up on.
    pub failed: Vec<RunEvent>,
}

/// Atomically claim the oldest queued run of `org` for one of `repos`, unless
/// the org already has `max_running` runs in progress (its plan's parallel limit).
///
/// Least busy first: claims are pulled, so the first machine to ask would win.
/// When `slots` says how loaded the asking machine is, an unpinned run younger
/// than [`LEAST_BUSY_GRACE_SECS`] is skipped while another machine that can run
/// it has more free slots. Runs of an agent whose usage limit this machine hit
/// are skipped until the limit resets.
///
/// A message is only claimable once every earlier message of its thread has
/// finished (and any run moved off a lost machine, which takes the place of the
/// message it replaces), and only by the machine that ran the thread last (where
/// the session lives); one queued behind a busy run resumes the latest session
/// there. A moved run itself is exempt: it starts afresh on another machine.
#[allow(clippy::too_many_arguments)]
pub async fn claim_run(
    pool: &PgPool,
    org: Uuid,
    worker_id: &str,
    repos: &[String],
    busy_repos: &[String],
    agents: &[String],
    slots: Option<&Slots>,
    kinds: &[String],
    max_running: Option<i64>,
) -> sqlx::Result<Claimed> {
    let free = slots.map(|s| s.parallel.saturating_sub(s.active) as i32);
    if let Some(s) = slots {
        sqlx::query("UPDATE workers SET slots_parallel = $2, slots_active = $3 WHERE id = $1 AND org_id = $4")
            .bind(worker_id)
            .bind(s.parallel as i32)
            .bind(s.active as i32)
            .bind(org)
            .execute(pool)
            .await?;
    }
    let mut failed = Vec::new();
    // Each pass either claims a run, finds none, or fails one message it can't start and looks again.
    for _ in 0..=MAX_QUEUED_MESSAGES {
        let mut tx = pool.begin().await?;
        if let Some(max) = max_running {
            // Serialise claims within the org so two workers cannot both take the last slot.
            sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(org.to_string()).execute(&mut *tx).await?;
            let running: i64 = sqlx::query("SELECT count(*) AS n FROM runs WHERE org_id = $1 AND status = 'running'")
                .bind(org)
                .fetch_one(&mut *tx)
                .await?
                .get("n");
            if running >= max {
                tx.commit().await?;
                return Ok(Claimed { run: None, failed });
            }
        }
        let row = sqlx::query(&format!(
            "UPDATE runs SET status = 'running', worker_id = $1, started_at = now()
             WHERE id = (
                SELECT r.id FROM runs r WHERE r.status = 'queued' AND r.org_id = $9 AND r.repo = ANY($2)
                  AND NOT (r.repo = ANY($3))
                  AND (r.start_at IS NULL OR r.start_at <= now())
                  AND r.created_by IS NOT DISTINCT FROM (SELECT o.owner_id FROM workers o WHERE o.org_id = $9 AND o.id = $1)
                  AND COALESCE(r.pinned_worker_id,
                        (SELECT p.worker_id FROM runs p
                          WHERE r.parent_id IS NOT NULL AND r.moved_from IS NULL
                            AND (p.id = r.parent_id OR p.parent_id = r.parent_id) AND p.worker_id IS NOT NULL
                          ORDER BY p.created_at DESC LIMIT 1),
                        $1) = $1
                  AND NOT EXISTS (
                        SELECT 1 FROM runs p
                         WHERE r.parent_id IS NOT NULL AND r.moved_from IS NULL
                           AND (p.id = r.parent_id OR p.parent_id = r.parent_id)
                           AND p.id <> r.id AND (p.created_at < r.created_at OR p.moved_from IS NOT NULL)
                           AND p.status IN ('queued', 'running'))
                  AND (NOT ($1 = ANY(r.excluded_worker_ids)) OR COALESCE(r.start_at, r.created_at) < now() - make_interval(secs => $7))
                  AND r.agent = ANY($4)
                  AND r.kind = ANY($8)
                  AND (r.budget_id IS NULL OR (
                        'budget_openrouter' = ANY($8)
                        AND r.budget_cap_micros IS NOT NULL
                        AND EXISTS (
                            SELECT 1 FROM budgets b
                             WHERE b.id = r.budget_id
                               AND b.status = 'ready'
                               AND b.worker_id = $1
                        )
                  ))
                  AND (r.forked_from IS NULL OR 'fork' = ANY($8))
                  AND (r.forked_from IS NULL OR r.resume_from_branch IS NULL OR NOT EXISTS (
                        SELECT 1 FROM runs h WHERE h.kind = 'handoff' AND h.context = r.id::text AND h.org_id = $9
                           AND h.status IN ('queued', 'running') AND h.created_at > now() - make_interval(secs => $10)))
                  AND NOT EXISTS (SELECT 1 FROM worker_limits l WHERE l.org_id = $9 AND l.worker_id = $1 AND l.agent = r.agent AND l.until > now())
                  AND ($5::int IS NULL OR r.pinned_worker_id IS NOT NULL
                       OR (r.parent_id IS NOT NULL AND r.moved_from IS NULL)
                       OR COALESCE(r.start_at, r.created_at) < now() - make_interval(secs => $6)
                       OR NOT EXISTS (SELECT 1 FROM workers w WHERE w.id <> $1 AND {CAN_RUN}
                                      AND w.slots_parallel - w.slots_active > $5))
                ORDER BY COALESCE(r.start_at, r.created_at) LIMIT 1 FOR UPDATE OF r SKIP LOCKED
             )
             RETURNING {RUN_COLS}"
        ))
        .bind(worker_id)
        .bind(repos)
        .bind(busy_repos)
        .bind(agents)
        .bind(free)
        .bind(LEAST_BUSY_GRACE_SECS as f64)
        .bind(EXCLUSION_GRACE_SECS as f64)
        .bind(kinds)
        .bind(org)
        .bind(HANDOFF_WAIT_SECS as f64)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(Claimed { run: None, failed });
        };
        let mut run = row_to_run(&row);
        // (A restore carries the thread's session itself and starts no agent.)
        if let (Some(root), None, None, "agent") = (run.parent_id, &run.resume_session_id, &run.moved_from, run.kind.as_str()) {
            // A message that waited behind another, or one that switches agents: continue this agent's
            // latest session on this machine, or start a new one with a transcript when there is none
            // (another agent spoke since, or the earlier message ended before its agent got going).
            // (A run moved to another machine is created after the messages waiting behind it.)
            let earlier: Vec<Run> = thread_runs(pool, org, root)
                .await?
                .into_iter()
                .filter(|r| r.id != run.id && (r.created_at < run.created_at || r.moved_from.is_some()))
                .collect();
            let resumed = if run.review_of.is_some() {
                None
            } else {
                session_for(&earlier, run.agent, Some(worker_id))
            };
            let fail = match resumed {
                Some(sid) => {
                    sqlx::query("UPDATE runs SET resume_session_id = $2, pinned_worker_id = $3 WHERE id = $1")
                        .bind(run.id)
                        .bind(&sid)
                        .bind(worker_id)
                        .execute(&mut *tx)
                        .await?;
                    run.resume_session_id = Some(sid);
                    run.pinned_worker_id = Some(worker_id.to_string());
                    None
                }
                // Workers before forks don't pass `context` to the agent.
                None if !kinds.iter().any(|k| k == "fork") => Some(
                    "there is no session to continue, and this machine's sidefleet is too old to start a new one with the conversation so far; update it and send the message again",
                ),
                None => {
                    let mut history = Vec::with_capacity(earlier.len());
                    for r in earlier {
                        let events = events_since(pool, r.id, 0).await?;
                        history.push((r, events));
                    }
                    let context = crate::fork::transcript(&history, crate::fork::budget(&run.task));
                    sqlx::query("UPDATE runs SET context = $2, pinned_worker_id = $3 WHERE id = $1")
                        .bind(run.id)
                        .bind(&context)
                        .bind(worker_id)
                        .execute(&mut *tx)
                        .await?;
                    run.context = Some(context);
                    run.pinned_worker_id = Some(worker_id.to_string());
                    None
                }
            };
            if let Some(reason) = fail {
                sqlx::query("UPDATE runs SET status = 'failed', worker_id = NULL, started_at = NULL, finished_at = now(), result = $2 WHERE id = $1")
                    .bind(run.id)
                    .bind(json!({"error": reason}))
                    .execute(&mut *tx)
                    .await?;
                let ev = append_event_locked(&mut tx, run.id, "status", &json!({"status": "failed", "reason": reason})).await?;
                tx.commit().await?;
                failed.push(ev);
                continue;
            }
        }
        if run.forked_from.is_some() && run.resume_from_branch.is_some() {
            failed.extend(settle_handoff(&mut tx, org, &mut run).await?);
        }
        // One slot fewer free here until the next heartbeat or claim says otherwise.
        sqlx::query("UPDATE workers SET slots_active = slots_active + 1 WHERE id = $1 AND org_id = $2 AND slots_active IS NOT NULL")
            .bind(worker_id)
            .bind(org)
            .execute(&mut *tx)
            .await?;
        let ev = append_event_locked(
            &mut tx,
            run.id,
            "status",
            &json!({"status": "running", "worker_id": worker_id}),
        )
        .await?;
        tx.commit().await?;
        return Ok(Claimed { run: Some((run, ev)), failed });
    }
    Ok(Claimed { run: None, failed })
}

pub enum FinishOutcome {
    /// Finished; the events to broadcast (a `usage_limit` event, then the status).
    Finished(Run, Vec<RunEvent>),
    /// The run hit this machine's usage limit, or the agent's sign-in had expired, and it went
    /// back in the queue.
    Requeued(Run, Vec<RunEvent>),
    NotFound,
    NotOwner,
    AlreadyFinished(Run),
}

/// How long a machine is left alone after a usage limit with no reset time.
const DEFAULT_LIMIT_SECS: i64 = 3600;

#[allow(clippy::too_many_arguments)]
pub async fn finish_run(
    pool: &PgPool,
    org: Uuid,
    run_id: Uuid,
    worker_id: &str,
    status: RunStatus,
    result: Option<Value>,
    usage_limit: Option<&UsageLimit>,
    signed_out: Option<&str>,
) -> sqlx::Result<FinishOutcome> {
    debug_assert!(status.is_terminal());
    let mut tx = pool.begin().await?;
    let Some(run) = lock_run(&mut tx, Some(org), run_id).await? else {
        return Ok(FinishOutcome::NotFound);
    };
    if run.worker_id.as_deref() != Some(worker_id) {
        return Ok(FinishOutcome::NotOwner);
    }
    if run.status != RunStatus::Running {
        return Ok(FinishOutcome::AlreadyFinished(run));
    }
    let mut result = result;
    // Whatever the agent was still waiting on can no longer be answered.
    let mut events = crate::approvals::cancel_pending(&mut tx, run_id).await?;
    if let (Some(message), RunStatus::Failed, None) = (signed_out, status, run.budget_id) {
        // The agent's sign-in on this machine expired: that machine takes no more tasks for
        // it (until it is signed in again). A review run finishes as failed instead of
        // requeueing so it doesn't block the thread.
        let message: String = sidefleet_core::redact(message).chars().take(300).collect();
        sqlx::query(
            "UPDATE workers SET capabilities = jsonb_set(capabilities, '{signed_out}',
                    COALESCE(capabilities->'signed_out', '[]'::jsonb) || jsonb_build_array(jsonb_build_object('agent', $2::text, 'since', now(), 'message', $3::text)))
              WHERE id = $1 AND token_hash = (SELECT token_hash FROM workers WHERE org_id = $4 AND id = $1)
                AND NOT (COALESCE(capabilities->'signed_out', '[]'::jsonb) @> jsonb_build_array(jsonb_build_object('agent', $2::text)))",
        )
        .bind(worker_id)
        .bind(run.agent.as_str())
        .bind(&message)
        .bind(org)
        .execute(&mut *tx)
        .await?;
        if run.review_of.is_some() {
            if result.is_none() {
                result = Some(json!({"error": format!("{} is signed out on this machine: {message}", run.agent.display_name())}));
            }
        } else {
            let machine: String = sqlx::query_scalar("SELECT display_name FROM workers WHERE org_id = $1 AND id = $2")
                .bind(org)
                .bind(worker_id)
                .fetch_optional(&mut *tx)
                .await?
                .unwrap_or_else(|| worker_id.to_string());
            // Another machine may take it now, unless the thread must stay on this one.
            let elsewhere: bool = run.pinned_worker_id.is_none()
                && sqlx::query(&format!("SELECT EXISTS (SELECT 1 FROM workers w WHERE w.id <> $2 AND {CAN_RUN}) AS ok FROM runs r WHERE r.id = $1"))
                    .bind(run_id)
                    .bind(worker_id)
                    .fetch_one(&mut *tx)
                    .await?
                    .get::<bool, _>("ok");
            let row = sqlx::query(&format!(
                "UPDATE runs SET status = 'queued', worker_id = NULL, started_at = NULL, session_id = NULL WHERE id = $1 RETURNING {RUN_COLS}"
            ))
            .bind(run_id)
            .fetch_one(&mut *tx)
            .await?;
            let name = run.agent.display_name();
            let waiting = if elsewhere {
                format!("{name} is signed out on {machine}; another machine will take it.")
            } else {
                format!("{name} is signed out on {machine}, and no other machine can take it. It waits until {name} is signed in again.")
            };
            events.push(
                append_event_locked(
                    &mut tx,
                    run_id,
                    "status",
                    &json!({"status": "queued", "reason": "signed out", "agent": run.agent.as_str(), "worker_id": worker_id,
                            "machine": machine, "message": message, "elsewhere": elsewhere, "note": waiting}),
                )
                .await?,
            );
            tx.commit().await?;
            return Ok(FinishOutcome::Requeued(row_to_run(&row), events));
        }
    }
    if let (Some(limit), RunStatus::Failed, None) = (usage_limit, status, run.budget_id) {
        // The reset time the agent reported, if it is ahead of us; otherwise an hour.
        let now = Utc::now();
        let until = limit
            .resets_at
            .filter(|t| *t > now && *t < now + chrono::Duration::days(8))
            .unwrap_or(now + chrono::Duration::seconds(DEFAULT_LIMIT_SECS));
        sqlx::query(
            "INSERT INTO worker_limits (worker_id, agent, until, org_id) VALUES ($1, $2, $3, $4)
             ON CONFLICT (org_id, worker_id, agent) DO UPDATE SET until = EXCLUDED.until",
        )
        .bind(worker_id)
        .bind(run.agent.as_str())
        .bind(until)
        .bind(org)
        .execute(&mut *tx)
        .await?;
        events.push(
            append_event_locked(&mut tx, run_id, "usage_limit", &json!({"worker_id": worker_id, "agent": run.agent.as_str(), "until": until}))
                .await?,
        );
        // Once, and only when it may run anywhere and another machine can take it now.
        let requeue = run.pinned_worker_id.is_none()
            && sqlx::query(&format!(
                "SELECT r.requeues = 0 AND EXISTS (SELECT 1 FROM workers w WHERE w.id <> $2 AND {CAN_RUN}) AS ok
                 FROM runs r WHERE r.id = $1"
            ))
            .bind(run_id)
            .bind(worker_id)
            .fetch_one(&mut *tx)
            .await?
            .get::<bool, _>("ok");
        if requeue {
            let row = sqlx::query(&format!(
                "UPDATE runs SET status = 'queued', worker_id = NULL, started_at = NULL, session_id = NULL,
                 requeues = requeues + 1 WHERE id = $1 RETURNING {RUN_COLS}"
            ))
            .bind(run_id)
            .fetch_one(&mut *tx)
            .await?;
            events.push(
                append_event_locked(
                    &mut tx,
                    run_id,
                    "status",
                    &json!({"status": "queued", "reason": "usage limit", "requeued_from": worker_id}),
                )
                .await?,
            );
            tx.commit().await?;
            return Ok(FinishOutcome::Requeued(row_to_run(&row), events));
        }
    }
    let result = result.map(|r| sidefleet_core::redact::redact_json(&r));
    let verdict = if run.review_of.is_some() && status == RunStatus::Succeeded {
        let mut text = result
            .as_ref()
            .and_then(|r| r.get("result").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_default();
        if text.trim().is_empty() {
            text = sqlx::query_scalar::<_, String>(
                "SELECT COALESCE(NULLIF(payload->>'result', ''), payload->>'text')
                   FROM run_events
                  WHERE run_id = $1 AND kind IN ('result', 'assistant_text')
                    AND COALESCE(NULLIF(payload->>'result', ''), payload->>'text') IS NOT NULL
                  ORDER BY (kind = 'result') DESC, seq DESC LIMIT 1",
            )
            .bind(run_id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_default();
        }
        let parsed = crate::review::parse_verdict(&text);
        Some(json!(parsed))
    } else {
        None
    };
    let row = sqlx::query(&format!(
        "UPDATE runs
            SET status = $2,
                finished_at = now(),
                result = $3,
                verdict = $4,
                review_pending = (budget_id IS NOT NULL AND $2 = 'succeeded' AND kind = 'agent' AND review_of IS NULL)
          WHERE id = $1 RETURNING {RUN_COLS}"
    ))
    .bind(run_id)
    .bind(status.as_str())
    .bind(&result)
    .bind(&verdict)
    .fetch_one(&mut *tx)
    .await?;
    let finished = row_to_run(&row);
    crate::usage::record_run_usage(&mut tx, org, &finished, result.as_ref()).await?;
    if let Some(v) = &verdict {
        let mut payload = v.clone();
        payload["review_of"] = json!(run.review_of);
        payload["agent"] = json!(run.agent.as_str());
        events.push(append_event_locked(&mut tx, run_id, "review_verdict", &payload).await?);
    }
    events.push(append_event_locked(&mut tx, run_id, "status", &status_payload(status)).await?);
    tx.commit().await?;
    // For succeeded agent work runs, routes::finish_run runs review::after_finish first (which may
    // queue a budgeted judge run) and then calls maybe_complete_budget_best_effort.
    let may_queue_judge = finished.status == RunStatus::Succeeded
        && finished.kind == "agent"
        && finished.review_of.is_none();
    if !may_queue_judge {
        if let Some(budget_id) = finished.budget_id {
            crate::budgets::maybe_complete_budget_best_effort(pool, budget_id).await;
        }
    }
    Ok(FinishOutcome::Finished(finished, events))
}

/// Runs assigned to `worker_id` that are `running` but not in `active`: the
/// worker lost them (restart, crash). Mark them finished so stops and replies
/// are not left waiting forever. A run that had a stop pending becomes
/// `stopped`; a failover run is moved to another machine; otherwise `failed`.
/// When `min_age_secs > 0`, runs claimed more recently than that are left
/// alone so an in-flight heartbeat that left the worker before `claim`
/// returned cannot fail a freshly claimed run.
pub async fn reconcile_worker_runs(pool: &PgPool, org: Uuid, worker_id: &str, active: &[Uuid], min_age_secs: i64) -> sqlx::Result<Vec<RunEvent>> {
    let rows = sqlx::query(
        "SELECT id FROM runs
         WHERE status = 'running' AND worker_id = $1 AND org_id = $3 AND NOT (id = ANY($2))
           AND ($4::float8 <= 0 OR started_at < now() - make_interval(secs => $4))",
    )
    .bind(worker_id)
    .bind(active)
    .bind(org)
    .bind(min_age_secs as f64)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let id: Uuid = row.get("id");
        let mut tx = pool.begin().await?;
        let Some(run) = lock_run(&mut tx, Some(org), id).await? else { continue };
        if run.status != RunStatus::Running || active.contains(&id) {
            continue;
        }
        out.extend(crate::approvals::cancel_pending(&mut tx, id).await?);
        let reason = format!("the worker {worker_id} restarted while this run was in progress");
        if let Some(evs) = move_lost_run(&mut tx, &run, worker_id, &reason).await? {
            tx.commit().await?;
            out.extend(evs);
            continue;
        }
        let status = if run.stop_requested { RunStatus::Stopped } else { RunStatus::Failed };
        sqlx::query("UPDATE runs SET status = $2, finished_at = now(), result = $3 WHERE id = $1")
            .bind(id)
            .bind(status.as_str())
            .bind(json!({"error": reason}))
            .execute(&mut *tx)
            .await?;
        let ev = append_event_locked(&mut tx, id, "status", &json!({"status": status.as_str(), "reason": "worker restarted"})).await?;
        tx.commit().await?;
        if let Some(bid) = run.budget_id {
            crate::budgets::maybe_complete_budget_best_effort(pool, bid).await;
        }
        out.push(ev);
    }
    Ok(out)
}

/// Fail running runs whose worker has not heart-beaten for `stale_secs`; a
/// failover run is moved to another machine instead.
pub async fn reap_orphaned_runs(pool: &PgPool, stale_secs: i64) -> sqlx::Result<Vec<RunEvent>> {
    let rows = sqlx::query(
        "SELECT r.id FROM runs r JOIN workers w ON w.id = r.worker_id AND w.org_id = r.org_id
         WHERE r.status = 'running' AND w.last_heartbeat_at < now() - make_interval(secs => $1)",
    )
    .bind(stale_secs as f64)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let id: Uuid = row.get("id");
        let mut tx = pool.begin().await?;
        let Some(run) = lock_run(&mut tx, None, id).await? else { continue };
        if run.status != RunStatus::Running {
            continue;
        }
        out.extend(crate::approvals::cancel_pending(&mut tx, id).await?);
        let reason = "worker stopped heart-beating while the run was in progress";
        let worker = run.worker_id.clone().unwrap_or_default();
        if let Some(evs) = move_lost_run(&mut tx, &run, &worker, reason).await? {
            tx.commit().await?;
            out.extend(evs);
            continue;
        }
        sqlx::query(
            "UPDATE runs SET status = 'failed', finished_at = now(), result = $2 WHERE id = $1",
        )
        .bind(id)
        .bind(json!({"error": reason}))
        .execute(&mut *tx)
        .await?;
        let ev = append_event_locked(&mut tx, id, "status", &json!({"status": "failed", "reason": "worker lost"})).await?;
        tx.commit().await?;
        if let Some(budget_id) = run.budget_id {
            crate::budgets::maybe_complete_budget_best_effort(pool, budget_id).await;
        }
        out.push(ev);
    }
    Ok(out)
}

/// Stop running runs whose stop was asked for over `grace_secs` ago: their worker
/// is still heart-beating but is not acting on it (stuck after the agent exited,
/// or too old to know how), and the thread's next message waits behind them.
/// A late finish from the worker is then ignored.
pub async fn stop_unresponsive_runs(pool: &PgPool, grace_secs: i64) -> sqlx::Result<Vec<RunEvent>> {
    let rows = sqlx::query(
        "SELECT id FROM runs
         WHERE status = 'running' AND stop_requested AND stop_requested_at < now() - make_interval(secs => $1)",
    )
    .bind(grace_secs as f64)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let id: Uuid = row.get("id");
        let mut tx = pool.begin().await?;
        let Some(run) = lock_run(&mut tx, None, id).await? else { continue };
        if run.status != RunStatus::Running {
            continue;
        }
        out.extend(crate::approvals::cancel_pending(&mut tx, id).await?);
        sqlx::query("UPDATE runs SET status = 'stopped', finished_at = now(), result = $2 WHERE id = $1")
            .bind(id)
            .bind(json!({"reason": "stopped; the worker did not act on the stop"}))
            .execute(&mut *tx)
            .await?;
        let ev = append_event_locked(&mut tx, id, "status", &json!({"status": "stopped", "reason": "worker unresponsive"})).await?;
        tx.commit().await?;
        if let Some(budget_id) = run.budget_id {
            crate::budgets::maybe_complete_budget_best_effort(pool, budget_id).await;
        }
        out.push(ev);
    }
    Ok(out)
}

/// How long the machine that lost a run is kept from claiming its replacement.
/// After this, with no other machine having taken it, the original may continue
/// it (a single laptop that slept should not leave the task queued forever).
pub const EXCLUSION_GRACE_SECS: i64 = 600;

/// Size cap of the thread digest written into a moved run's task.
const DIGEST_MAX_BYTES: usize = 8 * 1024;

/// Move a lost failover run (row locked by the caller): mark it failed with
/// reason "worker lost, moved" and queue a replacement in the same thread that
/// any other machine may claim, continuing from the last pushed checkpoint.
/// Returns None (nothing done) unless the run opted in, was not itself a move,
/// and had no stop pending. Returns the events to broadcast.
async fn move_lost_run(
    tx: &mut Transaction<'_, Postgres>,
    run: &Run,
    lost_worker: &str,
    why: &str,
) -> sqlx::Result<Option<Vec<RunEvent>>> {
    if run.budget_id.is_some() {
        return Ok(None);
    }
    if !run.failover || run.moved_from.is_some() || run.stop_requested || run.review_of.is_some() {
        return Ok(None);
    }
    let root_id = run.parent_id.unwrap_or(run.id);
    // The latest pushed checkpoint anywhere in the thread (they share one branch).
    let checkpoint: Option<Value> = sqlx::query(
        "SELECT e.payload FROM run_events e JOIN runs r ON r.id = e.run_id
         WHERE (r.id = $1 OR r.parent_id = $1) AND e.kind = 'checkpoint' AND e.payload ? 'sha' AND e.payload ? 'branch'
         ORDER BY e.at DESC, e.seq DESC LIMIT 1",
    )
    .bind(root_id)
    .fetch_optional(&mut **tx)
    .await?
    .map(|r| r.get("payload"));
    let branch = checkpoint.as_ref().and_then(|c| c["branch"].as_str()).map(str::to_string);
    let sha = checkpoint.as_ref().and_then(|c| c["sha"].as_str()).unwrap_or("").to_string();

    let digest = thread_digest(tx, root_id, run.id).await?;
    let mut task = format!(
        "{}\n\n---\nSidefleet moved this task to this machine: the machine running it ({lost_worker}) stopped responding.",
        run.task
    );
    if !digest.is_empty() {
        task.push_str(&format!(" What happened so far:\n\n{digest}\n"));
    }
    match &branch {
        Some(b) => task.push_str(&format!("\nContinue from branch {b} at {sha}; it has your work so far.")),
        None => task.push_str("\nNo work was pushed before the machine dropped; start from the repository as it is."),
    }

    let new_id = Uuid::new_v4();
    let row = sqlx::query(&format!(
        "INSERT INTO runs (id, task, model, repo, status, parent_id, permission_mode, isolation, agent,
                           failover, moved_from, resume_from_branch, excluded_worker_ids, images, files, org_id, effort, created_by, room_id)
         VALUES ($1, $2, $3, $4, 'queued', $5, $6, $7, $8, true, $9, $10, ARRAY[$11], $12, $16,
                 (SELECT org_id FROM runs WHERE id = $9), $13, $14, $15) RETURNING {RUN_COLS}"
    ))
    .bind(new_id)
    .bind(&task)
    .bind(&run.model)
    .bind(&run.repo)
    .bind(root_id)
    .bind(&run.permission_mode)
    .bind(&run.isolation)
    .bind(run.agent.as_str())
    .bind(run.id)
    .bind(branch.as_ref().filter(|_| run.isolation == "worktree"))
    .bind(lost_worker)
    .bind(json!(run.images))
    .bind(&run.effort)
    .bind(run.created_by)
    .bind(run.room_id)
    .bind(json!(run.files))
    .fetch_one(&mut **tx)
    .await?;
    let moved = row_to_run(&row);

    sqlx::query("UPDATE runs SET status = 'failed', finished_at = now(), result = $2 WHERE id = $1")
        .bind(run.id)
        .bind(json!({"error": format!("{why}; moved to another machine"), "moved_to": new_id}))
        .execute(&mut **tx)
        .await?;
    let lost_ev = append_event_locked(
        tx,
        run.id,
        "status",
        &json!({"status": "failed", "reason": "worker lost, moved", "moved_to": new_id, "lost_worker": lost_worker}),
    )
    .await?;
    let queued_ev = append_event_locked(
        tx,
        new_id,
        "status",
        &json!({"status": "queued", "moved_from": run.id, "lost_worker": lost_worker, "branch": branch, "sha": sha}),
    )
    .await?;
    tracing::info!(lost = %run.id, moved = %moved.id, worker = lost_worker, branch = ?moved.resume_from_branch, "moved a lost run");
    Ok(Some(vec![lost_ev, queued_ev]))
}

/// A short plain-text account of a thread for a run that continues it without
/// the agent's session: each message, what the agent said and the tools it
/// used. The lost run's own message is left out (it heads the new task). Keeps
/// the most recent part when over the cap.
async fn thread_digest(tx: &mut Transaction<'_, Postgres>, root_id: Uuid, lost_id: Uuid) -> sqlx::Result<String> {
    let runs = sqlx::query("SELECT id, task, review_of FROM runs WHERE id = $1 OR parent_id = $1 ORDER BY created_at")
        .bind(root_id)
        .fetch_all(&mut **tx)
        .await?;
    let mut lines: Vec<String> = Vec::new();
    for r in &runs {
        let id: Uuid = r.get("id");
        let is_review = r.get::<Option<Uuid>, _>("review_of").is_some();
        if id != lost_id && !is_review {
            lines.push(format!("User: {}", clip(r.get::<&str, _>("task"), 600)));
        }
        let evs = sqlx::query(
            "SELECT kind, payload FROM run_events WHERE run_id = $1 AND kind IN ('assistant_text', 'tool_use') ORDER BY seq",
        )
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        for e in evs {
            let p: Value = e.get("payload");
            match e.get::<&str, _>("kind") {
                "assistant_text" => lines.push(format!("Assistant: {}", clip(p["text"].as_str().unwrap_or(""), 600))),
                _ => lines.push(format!(
                    "- {} {}",
                    p["name"].as_str().unwrap_or("tool"),
                    clip(p["summary"].as_str().unwrap_or(""), 200)
                )),
            }
        }
    }
    // Newest lines first until the budget runs out.
    let marker = "(earlier steps omitted)";
    let mut kept: Vec<&str> = Vec::new();
    let mut used = 0;
    for l in lines.iter().rev() {
        if used + l.len() + 1 > DIGEST_MAX_BYTES - marker.len() - 1 {
            kept.push(marker);
            break;
        }
        used += l.len() + 1;
        kept.push(l);
    }
    kept.reverse();
    Ok(kept.join("\n"))
}

/// At most `max` bytes on a char boundary, on one line, with an ellipsis when cut.
fn clip(s: &str, max: usize) -> String {
    let s = s.trim().replace('\n', " ");
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

// ---- workers ----

pub async fn upsert_worker(
    pool: &PgPool,
    org: Uuid,
    id: &str,
    display_name: &str,
    token_hash: &str,
    caps: &Capabilities,
) -> sqlx::Result<Option<Worker>> {
    let row = sqlx::query(
        "INSERT INTO workers (id, display_name, token_hash, capabilities, last_heartbeat_at, slots_parallel, slots_active, org_id, owner_id)
         VALUES ($1, $2, $3, $4, now(), $5, $6, $7, (SELECT t.owner_id FROM worker_tokens t WHERE t.token_hash = $3 AND t.org_id = $7))
         ON CONFLICT (org_id, id) DO UPDATE SET display_name = EXCLUDED.display_name, owner_id = EXCLUDED.owner_id,
            token_hash = EXCLUDED.token_hash, capabilities = EXCLUDED.capabilities,
            last_heartbeat_at = now(), update_requested = false,
            slots_parallel = EXCLUDED.slots_parallel, slots_active = EXCLUDED.slots_active
         -- A machine id registered by one person can't be taken over with another person's token.
         WHERE workers.owner_id IS NOT DISTINCT FROM EXCLUDED.owner_id
         RETURNING id, display_name, capabilities, last_heartbeat_at",
    )
    .bind(id)
    .bind(display_name)
    .bind(token_hash)
    .bind(serde_json::to_value(caps).unwrap_or(Value::Null))
    .bind(caps.slots.as_ref().map(|s| s.parallel as i32))
    .bind(caps.slots.as_ref().map(|s| s.active as i32))
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_worker))
}

/// Returns false when the worker is unknown or registered with a different token.
/// Workers send Claude Code's commands only when they change, so a heartbeat
/// without them keeps the ones stored.
pub async fn heartbeat(
    pool: &PgPool,
    org: Uuid,
    id: &str,
    token_hash: &str,
    caps: &Capabilities,
) -> sqlx::Result<bool> {
    let res = sqlx::query(
        "UPDATE workers SET capabilities = CASE
                WHEN $3::jsonb #> '{agents,claude}' IS NOT NULL AND NOT ($3::jsonb #> '{agents,claude}' ? 'commands')
                     AND capabilities #> '{agents,claude,commands}' IS NOT NULL
                THEN jsonb_set($3::jsonb, '{agents,claude,commands}', capabilities #> '{agents,claude,commands}')
                ELSE $3::jsonb END,
            last_heartbeat_at = now(),
            slots_parallel = $4, slots_active = $5
         WHERE id = $1 AND token_hash = $2 AND org_id = $6",
    )
    .bind(id)
    .bind(token_hash)
    .bind(serde_json::to_value(caps).unwrap_or(Value::Null))
    .bind(caps.slots.as_ref().map(|s| s.parallel as i32))
    .bind(caps.slots.as_ref().map(|s| s.active as i32))
    .bind(org)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn worker_owns_token(pool: &PgPool, org: Uuid, id: &str, token_hash: &str) -> sqlx::Result<bool> {
    let row = sqlx::query("SELECT 1 AS ok FROM workers WHERE id = $1 AND token_hash = $2 AND org_id = $3")
        .bind(id)
        .bind(token_hash)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.is_some())
}

/// The orgs among `orgs` where machine `id` is registered with this token, in the order given.
/// Ids are only unique per org: another member can hold the same id in an org this token also
/// serves, and that org's row is theirs, not this machine's.
pub async fn machine_orgs(pool: &PgPool, orgs: &[Uuid], id: &str, token_hash: &str) -> sqlx::Result<Vec<Uuid>> {
    let rows = sqlx::query("SELECT org_id FROM workers WHERE id = $1 AND token_hash = $2 AND org_id = ANY($3)")
        .bind(id)
        .bind(token_hash)
        .bind(orgs)
        .fetch_all(pool)
        .await?;
    let bound: Vec<Uuid> = rows.iter().map(|r| r.get("org_id")).collect();
    Ok(orgs.iter().copied().filter(|o| bound.contains(o)).collect())
}

pub async fn worker_exists(pool: &PgPool, org: Uuid, id: &str) -> sqlx::Result<bool> {
    let row = sqlx::query("SELECT 1 AS ok FROM workers WHERE id = $1 AND org_id = $2").bind(id).bind(org).fetch_optional(pool).await?;
    Ok(row.is_some())
}

/// Machines that count against `org`'s plan: those connected to it, not members' machines from
/// their other orgs that also serve it.
pub async fn count_workers(pool: &PgPool, org: Uuid) -> sqlx::Result<i64> {
    Ok(sqlx::query(
        "SELECT count(*) AS n FROM workers w WHERE w.org_id = $1
           AND NOT EXISTS (SELECT 1 FROM worker_tokens t WHERE t.token_hash = w.token_hash AND t.org_id <> w.org_id)",
    )
    .bind(org)
    .fetch_one(pool)
    .await?
    .get("n"))
}

/// Machines of `org` that connected to another org and serve this one for their owner,
/// so they don't count against its plan.
pub async fn guest_workers(pool: &PgPool, org: Uuid) -> sqlx::Result<std::collections::HashSet<String>> {
    let rows = sqlx::query(
        "SELECT w.id FROM workers w WHERE w.org_id = $1
           AND EXISTS (SELECT 1 FROM worker_tokens t WHERE t.token_hash = w.token_hash AND t.org_id <> w.org_id)",
    )
    .bind(org)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|r| r.get("id")).collect())
}

/// List machine `id` (registered in `home`) in each of `orgs` too, with its home row's
/// details, so it shows and takes its owner's tasks there. A teammate's machine that already
/// has the id in an org keeps it. Copies in orgs it no longer serves (its owner left) are
/// dropped once no run points at them; until then they just go offline.
/// Returns how many copies were made or refreshed.
pub async fn sync_worker(pool: &PgPool, home: Uuid, orgs: &[Uuid], id: &str, token_hash: &str, registered: bool) -> sqlx::Result<u64> {
    let others: Vec<Uuid> = orgs.iter().copied().filter(|o| *o != home).collect();
    let synced = if others.is_empty() {
        0
    } else {
        sqlx::query(
            "INSERT INTO workers (org_id, id, display_name, token_hash, capabilities, last_heartbeat_at, slots_parallel, slots_active, owner_id)
             SELECT o, w.id, w.display_name, w.token_hash, w.capabilities, w.last_heartbeat_at, w.slots_parallel, w.slots_active, w.owner_id
             FROM workers w, unnest($3::uuid[]) AS o
             WHERE w.org_id = $1 AND w.id = $2 AND w.owner_id IS NOT NULL
             ON CONFLICT (org_id, id) DO UPDATE SET display_name = EXCLUDED.display_name, token_hash = EXCLUDED.token_hash,
                capabilities = EXCLUDED.capabilities, last_heartbeat_at = EXCLUDED.last_heartbeat_at,
                slots_parallel = EXCLUDED.slots_parallel, slots_active = EXCLUDED.slots_active,
                update_requested = workers.update_requested AND NOT $4
             WHERE workers.owner_id IS NOT DISTINCT FROM EXCLUDED.owner_id",
        )
        .bind(home)
        .bind(id)
        .bind(&others)
        .bind(registered)
        .execute(pool)
        .await?
        .rows_affected()
    };
    sqlx::query(
        "DELETE FROM workers w WHERE w.id = $1 AND w.token_hash = $2 AND NOT (w.org_id = ANY($3))
           AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.org_id = w.org_id AND r.worker_id = w.id)",
    )
    .bind(id)
    .bind(token_hash)
    .bind(orgs)
    .execute(pool)
    .await?;
    Ok(synced)
}

/// Forget a machine. Its runs stay (without a machine); a worker still holding a
/// valid token re-registers on its next heartbeat.
pub async fn delete_worker(pool: &PgPool, org: Uuid, id: &str) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE runs SET worker_id = NULL WHERE org_id = $1 AND worker_id = $2 AND status <> 'running'")
        .bind(org)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let busy = sqlx::query("SELECT 1 AS ok FROM runs WHERE org_id = $1 AND worker_id = $2").bind(org).bind(id).fetch_optional(&mut *tx).await?;
    if busy.is_some() {
        // A run is still in progress there; keep the machine until it ends.
        return Ok(false);
    }
    let res = sqlx::query("DELETE FROM workers WHERE org_id = $1 AND id = $2").bind(org).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(res.rows_affected() == 1)
}

/// Queued plus running runs, for the plan's parallel limit. Tasks scheduled for
/// later don't count until their time comes (claims still keep to the limit).
pub async fn count_active_runs(pool: &PgPool, org: Uuid) -> sqlx::Result<i64> {
    Ok(sqlx::query("SELECT count(*) AS n FROM runs WHERE org_id = $1 AND status IN ('queued', 'running') AND (start_at IS NULL OR start_at <= now())")
        .bind(org)
        .fetch_one(pool)
        .await?
        .get("n"))
}

/// One machine's capabilities in `org`.
pub async fn worker_capabilities(pool: &PgPool, org: Uuid, id: &str) -> sqlx::Result<Option<Capabilities>> {
    let row = sqlx::query("SELECT capabilities FROM workers WHERE id = $1 AND org_id = $2").bind(id).bind(org).fetch_optional(pool).await?;
    Ok(row.map(|r| serde_json::from_value(r.get::<Value, _>("capabilities")).unwrap_or_default()))
}

pub async fn list_workers(pool: &PgPool, org: Uuid) -> sqlx::Result<Vec<Worker>> {
    let rows = sqlx::query(
        "SELECT id, display_name, capabilities, last_heartbeat_at, update_requested FROM workers WHERE org_id = $1 ORDER BY display_name",
    )
    .bind(org)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_worker).collect())
}

/// Agents each machine may not use until their usage limit resets: worker id -> agent -> until.
pub async fn active_limits(pool: &PgPool, org: Uuid) -> sqlx::Result<std::collections::HashMap<String, serde_json::Map<String, Value>>> {
    let rows = sqlx::query("SELECT worker_id, agent, until FROM worker_limits WHERE org_id = $1 AND until > now()").bind(org).fetch_all(pool).await?;
    let mut out: std::collections::HashMap<String, serde_json::Map<String, Value>> = Default::default();
    for r in rows {
        let until: DateTime<Utc> = r.get("until");
        out.entry(r.get("worker_id")).or_default().insert(r.get("agent"), json!(until));
    }
    Ok(out)
}

pub fn is_online(last_heartbeat_at: DateTime<Utc>) -> bool {
    Utc::now().signed_duration_since(last_heartbeat_at).num_seconds() < 45
}

pub async fn list_added_repos(pool: &PgPool, org: Uuid) -> sqlx::Result<Vec<String>> {
    let rows = sqlx::query("SELECT name FROM added_repos WHERE org_id = $1 ORDER BY name").bind(org).fetch_all(pool).await?;
    Ok(rows.iter().map(|r| r.get("name")).collect())
}

/// Replace the whole added set in one transaction.
pub async fn set_added_repos(pool: &PgPool, org: Uuid, names: &[String]) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM added_repos WHERE org_id = $2 AND NOT (name = ANY($1))").bind(names).bind(org).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO added_repos (org_id, name) SELECT $2, unnest($1::text[]) ON CONFLICT DO NOTHING")
        .bind(names)
        .bind(org)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// The agents whose sign-in expired on machine `worker_id` (as the control plane holds it).
pub async fn signed_out_agents(pool: &PgPool, org: Uuid, worker_id: &str) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT e->>'agent' FROM workers w, jsonb_array_elements(COALESCE(w.capabilities->'signed_out', '[]'::jsonb)) e
          WHERE w.org_id = $1 AND w.id = $2",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::is_outdated;

    const SERVER: &str = "0.1.0 (2026-11-25 6c37830ab)";

    #[test]
    fn builds_compare_by_commit_not_date() {
        assert!(!is_outdated("0.1.0 (2026-11-26 6c37830ab)", SERVER, None), "same commit, built another day");
        assert!(!is_outdated("0.1.0 (2026-11-26 6c37830ab+)", SERVER, None), "same commit with local changes");
        assert!(is_outdated("0.1.0 (2026-11-11 ebff2862b)", SERVER, None));
        assert!(!is_outdated("0.1.0 (2026-11-11 6c37830)", SERVER, None), "shorter hash of the same commit");
    }

    #[test]
    fn an_unknown_commit_is_not_outdated() {
        assert!(!is_outdated("0.1.0 (2026-11-11 ebff2862b)", "0.1.0 (2026-11-25 unknown)", None));
        assert!(!is_outdated("0.1.0 (2026-11-11 unknown)", SERVER, None));
        assert!(!is_outdated("", SERVER, None));
        assert!(!is_outdated("0.1.0 (2026-11-11 ebff2862b)", "dev", None));
    }

    #[test]
    fn an_update_that_found_nothing_newer_is_not_offered_again() {
        let release = "0.1.0 (2026-11-11 ebff2862b)";
        assert!(!is_outdated(release, SERVER, Some(release)));
        assert!(is_outdated(release, SERVER, Some("0.1.0 (2026-11-06 1234567ab)")), "it moved on, and is still behind");
    }
}
