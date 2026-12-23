//! Benchmark budget envelopes (PR 1: existing-balance OpenRouter budgets).
//!
//! Budgets live in their own tables (`budgets`, `budget_key_spends`) rather than `approvals`,
//! use explicit creator confirmation (`caller.is_full()`), write tamper-evident records to
//! `control::audit`, and gate worker claims via `BUDGET_OPENROUTER_KIND`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sidefleet_core::{
    Budget, BudgetJob, BudgetPreparedRequest, BudgetSpendRequest, BudgetStatus, BudgetSyncedRequest,
};
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::auth::{Caller, WorkerAuth};
use crate::control::audit::{self, Actor, Investigate, NewRecord};
use crate::db;
use crate::AppState;

/// Minimum equal per-entry cap ($0.10).
pub const MIN_ENTRY_CAP_MICROS: i64 = 100_000;
/// Minimum equal per-judge cap ($0.05) — used in PR 2 when judge_slots_total > 0.
pub const MIN_JUDGE_CAP_MICROS: i64 = 50_000;
/// Lease duration before a Prepare or Sync job may be redispatched if a worker dropped it.
const DISPATCH_LEASE_SECS: i64 = 60;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "budgets database error");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "database error".into())
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/budgets/{id}", get(get_budget))
        .route("/v1/budgets/{id}/confirm", post(confirm_budget))
        .route("/v1/budgets/{id}/cancel", post(cancel_budget))
        .route("/v1/budgets/{id}/recheck", post(recheck_budget))
}

pub fn worker_router() -> Router<AppState> {
    Router::new()
        .route("/v1/worker/budgets/{id}/prepared", post(worker_prepared))
        .route("/v1/worker/budgets/{id}/synced", post(worker_synced))
        .route("/v1/worker/runs/{id}/budget-spend", post(worker_budget_spend))
}

const BUDGET_COLS: &str = "id, worker_id, benchmark_id, funding_mode, cap_micros, entry_cap_micros,     entry_slots_total, judge_cap_micros, judge_slots_total, judge_slots_used, spent_micros,     openrouter_balance_micros, status, created_by, confirmed_by, confirmed_at, expires_at, error,     created_at, updated_at";

pub fn row_to_budget(r: &PgRow) -> Budget {
    let status_str: String = r.get("status");
    Budget {
        id: r.get("id"),
        worker_id: r.get("worker_id"),
        benchmark_id: r.get("benchmark_id"),
        funding_mode: r.get("funding_mode"),
        cap_micros: r.get("cap_micros"),
        entry_cap_micros: r.get("entry_cap_micros"),
        entry_slots_total: r.get("entry_slots_total"),
        judge_cap_micros: r.get("judge_cap_micros"),
        judge_slots_total: r.get("judge_slots_total"),
        judge_slots_used: r.get("judge_slots_used"),
        spent_micros: r.get("spent_micros"),
        openrouter_balance_micros: r.get("openrouter_balance_micros"),
        status: BudgetStatus::parse(&status_str).unwrap_or(BudgetStatus::Failed),
        created_by: r.get("created_by"),
        confirmed_by: r.get("confirmed_by"),
        confirmed_at: r.get("confirmed_at"),
        expires_at: r.get("expires_at"),
        error: r.get("error"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

pub async fn load_budget(pool: &PgPool, org: Uuid, id: Uuid) -> sqlx::Result<Option<Budget>> {
    let row = sqlx::query(&format!("SELECT {BUDGET_COLS} FROM budgets WHERE id = $1 AND org_id = $2"))
        .bind(id)
        .bind(org)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(row_to_budget))
}

pub async fn load_budget_for_benchmark(pool: &PgPool, org: Uuid, benchmark_id: Uuid) -> sqlx::Result<Option<Budget>> {
    let row = sqlx::query(&format!(
        "SELECT {BUDGET_COLS} FROM budgets WHERE benchmark_id = $1 AND org_id = $2 ORDER BY created_at DESC LIMIT 1"
    ))
    .bind(benchmark_id)
    .bind(org)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_budget))
}

/// Compute equal per-entry (and optional 15% judge pool) caps in USD microdollars.
pub fn split_budget_caps(cap_micros: i64, entry_slots: i32, judge_slots: i32) -> Result<(i64, i64), String> {
    if cap_micros <= 0 || entry_slots <= 0 || judge_slots < 0 {
        return Err("invalid budget cap or slot counts".into());
    }
    let (entry_cap, judge_cap) = if judge_slots == 0 {
        (cap_micros / (entry_slots as i64), 0)
    } else {
        let judge_pool = cap_micros.saturating_mul(15) / 100;
        let judge_cap = judge_pool / (judge_slots as i64);
        let remaining = cap_micros - judge_cap * (judge_slots as i64);
        let entry_cap = remaining / (entry_slots as i64);
        (entry_cap, judge_cap)
    };
    if entry_cap < MIN_ENTRY_CAP_MICROS {
        return Err("budget cap is too small: each model needs at least $0.10".into());
    }
    if judge_slots > 0 && judge_cap < MIN_JUDGE_CAP_MICROS {
        return Err("budget cap is too small: each grader run needs at least $0.05".into());
    }
    Ok((entry_cap, judge_cap))
}

/// Transition all queued/running runs of a budget when the budget reaches a terminal state.
async fn halt_budget_runs_tx(
    tx: &mut Transaction<'_, Postgres>,
    budget_id: Uuid,
    queued_status: &str,
    reason: &str,
    stop_running: bool,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE runs SET status = $2, finished_at = now(), result = jsonb_build_object('error', $3::text)
          WHERE budget_id = $1 AND status = 'queued'",
    )
    .bind(budget_id)
    .bind(queued_status)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    if stop_running {
        sqlx::query("UPDATE runs SET stop_requested = true, stop_requested_at = COALESCE(stop_requested_at, now()) WHERE budget_id = $1 AND status = 'running'")
            .bind(budget_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Expire ONLY pre-ready budgets whose `expires_at` has passed (never touches `ready` budgets).
pub async fn expire_stale_budgets(pool: &PgPool) -> sqlx::Result<u64> {
    let mut tx = pool.begin().await?;
    let rows = sqlx::query(
        "UPDATE budgets
            SET status = 'expired', error = 'budget authorization expired', updated_at = now()
          WHERE status IN ('preparing', 'insufficient_balance', 'awaiting_confirmation')
            AND expires_at < now()
          RETURNING id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let count = rows.len() as u64;
    for r in rows {
        let bid: Uuid = r.get("id");
        halt_budget_runs_tx(&mut tx, bid, "failed", "budget authorization expired", false).await?;
    }
    // Safety net: also complete any `ready` budget whose runs have all reached terminal states
    // so a confirmed reservation can never stay pinned on a worker indefinitely.
    let completed = sqlx::query(
        "UPDATE budgets b
            SET status = 'completed', updated_at = now()
          WHERE b.status = 'ready'
            AND NOT EXISTS (
                SELECT 1 FROM runs r
                 WHERE r.budget_id = b.id
                   AND (
                       r.status IN ('queued', 'running')
                       OR (r.review_pending = true AND r.finished_at > now() - interval '60 seconds')
                   )
            )",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(count + completed)
}

/// Mark a `ready` budget as `completed` if all runs referencing it have reached terminal states.
/// Locks the budget row first (`FOR UPDATE`) so concurrent final-run completions never both see
/// the other run as still active and leave the budget stuck in `ready`.
pub async fn maybe_complete_budget_tx(tx: &mut Transaction<'_, Postgres>, budget_id: Uuid) -> sqlx::Result<bool> {
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM budgets WHERE id = $1 FOR UPDATE",
    )
    .bind(budget_id)
    .fetch_optional(&mut **tx)
    .await?;
    if status.as_deref() != Some("ready") {
        return Ok(false);
    }
    let active_runs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runs
          WHERE budget_id = $1
            AND (
                status IN ('queued', 'running')
                OR (review_pending = true AND finished_at > now() - interval '60 seconds')
            )",
    )
    .bind(budget_id)
    .fetch_one(&mut **tx)
    .await?;
    if active_runs > 0 {
        return Ok(false);
    }
    let res = sqlx::query(
        "UPDATE budgets SET status = 'completed', updated_at = now()
          WHERE id = $1 AND status = 'ready'",
    )
    .bind(budget_id)
    .execute(&mut **tx)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Post-commit wrapper around `maybe_complete_budget_tx` for run-ending paths so run updates
/// never hold row locks on `runs` while acquiring `FOR UPDATE` on `budgets` (avoids lock-order
/// inversion deadlocks with `halt_budget_runs_tx` callers).
pub async fn maybe_complete_budget(pool: &PgPool, budget_id: Uuid) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let completed = maybe_complete_budget_tx(&mut tx, budget_id).await?;
    tx.commit().await?;
    Ok(completed)
}

/// Best-effort post-commit wrapper around `maybe_complete_budget`. Never propagates errors
/// after the caller's primary transaction has already committed (so SSE events, follow-ups,
/// and batch loops are not dropped/aborted); `expire_stale_budgets` sweeps any missed budget.
pub async fn maybe_complete_budget_best_effort(pool: &PgPool, budget_id: Uuid) {
    if let Err(err) = maybe_complete_budget(pool, budget_id).await {
        tracing::warn!(%budget_id, error = %err, "post-commit maybe_complete_budget failed; background sweep will recover");
    }
}

/// Cancel any non-terminal budget attached to `benchmark_id` inside a benchmark deletion transaction.
/// Preserves the `budgets` row (`benchmark_id` will become NULL via ON DELETE SET NULL) and
/// `budget_key_spends` audit/spend history.
pub async fn cancel_benchmark_budget_tx(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    benchmark_id: Uuid,
    actor: Actor,
) -> sqlx::Result<()> {
    let rows = sqlx::query(
        "SELECT id, status FROM budgets WHERE org_id = $1 AND benchmark_id = $2 FOR UPDATE",
    )
    .bind(org)
    .bind(benchmark_id)
    .fetch_all(&mut **tx)
    .await?;
    for r in rows {
        let bid: Uuid = r.get("id");
        let status_s: String = r.get("status");
        let is_terminal = BudgetStatus::parse(&status_s).is_some_and(|st| st.is_terminal());
        if !is_terminal {
            sqlx::query(
                "UPDATE budgets SET status = 'cancelled', error = 'benchmark deleted', updated_at = now()
                  WHERE id = $1",
            )
            .bind(bid)
            .execute(&mut **tx)
            .await?;
            halt_budget_runs_tx(tx, bid, "stopped", "budget cancelled", true).await?;
            let _ = audit::append(
                tx,
                org,
                NewRecord {
                    actor: actor.clone(),
                    event: "budget.cancelled",
                    agent_id: None,
                    target: format!("budget:{bid}"),
                    detail: "Budget cancelled because its benchmark was deleted".into(),
                    data: Investigate {
                        what: format!("Cancelled budget {bid} on benchmark {benchmark_id} deletion"),
                        agent: "opencode".into(),
                        decided_by: actor.name.clone(),
                        outcome: "cancelled".into(),
                        ..Default::default()
                    },
                },
            )
            .await?;
        }
    }
    Ok(())
}

/// Return a budget-specific `queue_block` reason when a queued run is held by its budget envelope.
pub async fn queue_block_for_budget(pool: &PgPool, root: Uuid) -> sqlx::Result<Option<Value>> {
    let row = sqlx::query(
        "SELECT b.id AS budget_id, b.status, b.worker_id, b.cap_micros, b.openrouter_balance_micros,
                w.last_heartbeat_at
           FROM runs r
           JOIN budgets b ON b.id = r.budget_id
           LEFT JOIN workers w ON w.org_id = b.org_id AND w.id = b.worker_id
          WHERE (r.id = $1 OR r.parent_id = $1) AND r.status = 'queued' AND r.budget_id IS NOT NULL
          ORDER BY r.created_at LIMIT 1",
    )
    .bind(root)
    .fetch_optional(pool)
    .await?;
    let Some(r) = row else { return Ok(None) };
    let status: String = r.get("status");
    let worker_id: String = r.get("worker_id");
    let budget_id: Uuid = r.get("budget_id");
    let reason = match status.as_str() {
        "preparing" => "budget_preparing",
        "insufficient_balance" => "budget_insufficient_balance",
        "awaiting_confirmation" => "budget_awaiting_confirmation",
        "ready" => {
            let hb: Option<DateTime<Utc>> = r.get("last_heartbeat_at");
            if hb.is_some_and(db::is_online) {
                return Ok(None);
            }
            "budget_worker_offline"
        }
        _ => return Ok(None),
    };
    Ok(Some(json!({
        "reason": reason,
        "budget_id": budget_id,
        "status": status,
        "worker_id": worker_id,
    })))
}

/// Claim pending budget jobs (`Prepare`, `Confirm`, `Release`) for a budget-capable worker.
/// Only called when the worker advertised `BUDGET_OPENROUTER_KIND` in `ClaimRequest.kinds`.
pub async fn take_jobs(pool: &PgPool, orgs: &[Uuid], worker_id: &str) -> sqlx::Result<Vec<BudgetJob>> {
    // Expire stale pre-ready budgets opportunistically so workers receive Release promptly.
    let _ = expire_stale_budgets(pool).await;

    let mut jobs = Vec::new();
    let mut tx = pool.begin().await?;

    // 1. Prepare jobs (60s lease via prepare_dispatched_at; NEVER dispatches insufficient_balance).
    let prep_rows = sqlx::query(
        "UPDATE budgets
            SET prepare_dispatched_at = now(), updated_at = now()
          WHERE id IN (
              SELECT id FROM budgets
               WHERE org_id = ANY($1)
                 AND worker_id = $2
                 AND status = 'preparing'
                 AND (prepare_dispatched_at IS NULL
                      OR prepare_dispatched_at < now() - make_interval(secs => $3))
               ORDER BY created_at
               LIMIT 4
               FOR UPDATE SKIP LOCKED
          )
          RETURNING id, cap_micros, entry_cap_micros, entry_slots_total,
                    judge_cap_micros, judge_slots_total, expires_at",
    )
    .bind(orgs)
    .bind(worker_id)
    .bind(DISPATCH_LEASE_SECS as f64)
    .fetch_all(&mut *tx)
    .await?;

    for r in prep_rows {
        jobs.push(BudgetJob::Prepare {
            budget_id: r.get("id"),
            cap_micros: r.get("cap_micros"),
            entry_cap_micros: r.get("entry_cap_micros"),
            entry_slots_total: r.get("entry_slots_total"),
            judge_cap_micros: r.get("judge_cap_micros"),
            judge_slots_total: r.get("judge_slots_total"),
            expires_at: r.get("expires_at"),
        });
    }

    // 2. Confirm / Release sync jobs so the worker learns confirmation (no local expiry)
    //    and terminal states (release unused reservation).
    let sync_rows = sqlx::query(
        "UPDATE budgets
            SET worker_sync_dispatched_at = now(), updated_at = now()
          WHERE id IN (
              SELECT id FROM budgets
               WHERE org_id = ANY($1)
                 AND worker_id = $2
                 AND status IN ('ready', 'completed', 'exhausted', 'failed', 'cancelled', 'expired')
                 AND worker_synced_status IS DISTINCT FROM status
                 AND (worker_sync_dispatched_at IS NULL
                      OR worker_sync_dispatched_at < now() - make_interval(secs => $3))
               ORDER BY updated_at
               LIMIT 8
               FOR UPDATE SKIP LOCKED
          )
          RETURNING id, status, spent_micros, cap_micros, entry_cap_micros, entry_slots_total, judge_cap_micros, judge_slots_total",
    )
    .bind(orgs)
    .bind(worker_id)
    .bind(DISPATCH_LEASE_SECS as f64)
    .fetch_all(&mut *tx)
    .await?;

    for r in sync_rows {
        let budget_id: Uuid = r.get("id");
        let status_s: String = r.get("status");
        let spent_micros: i64 = r.get("spent_micros");
        match BudgetStatus::parse(&status_s) {
            Some(BudgetStatus::Ready) => jobs.push(BudgetJob::Confirm {
                budget_id,
                cap_micros: r.get("cap_micros"),
                entry_cap_micros: r.get("entry_cap_micros"),
                entry_slots_total: r.get("entry_slots_total"),
                judge_cap_micros: r.get("judge_cap_micros"),
                judge_slots_total: r.get("judge_slots_total"),
            }),
            Some(st) if st.is_terminal() => {
                jobs.push(BudgetJob::Release { budget_id, status: st, spent_micros });
            }
            _ => {}
        }
    }

    tx.commit().await?;
    Ok(jobs)
}

// ---- User endpoints ----

async fn get_budget(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Budget>, ApiError> {
    let Some(b) = load_budget(&state.pool, caller.org_id(), id).await? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "budget not found".into()));
    };
    Ok(Json(b))
}

async fn confirm_budget(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Budget>, ApiError> {
    if !caller.is_full() {
        return Err(ApiError(StatusCode::FORBIDDEN, "full session required to confirm a budget".into()));
    }
    let org = caller.org_id();
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(&format!(
        "SELECT {BUDGET_COLS} FROM budgets WHERE id = $1 AND org_id = $2 FOR UPDATE"
    ))
    .bind(id)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Err(ApiError(StatusCode::NOT_FOUND, "budget not found".into()));
    };
    let budget = row_to_budget(&r);
    if budget.created_by != caller.user_id() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only the user who created this budget can confirm it".into()));
    }
    if budget.status != BudgetStatus::AwaitingConfirmation {
        return Err(ApiError(
            StatusCode::CONFLICT,
            format!("budget cannot be confirmed in status '{}'", budget.status.as_str()),
        ));
    }
    if budget.expires_at < Utc::now() {
        sqlx::query(
            "UPDATE budgets SET status = 'expired', error = 'budget authorization expired', updated_at = now()
              WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        halt_budget_runs_tx(&mut tx, id, "failed", "budget authorization expired", false).await?;
        tx.commit().await?;
        return Err(ApiError(StatusCode::GONE, "budget confirmation window expired".into()));
    }

    let active_runs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runs WHERE budget_id = $1 AND status IN ('queued', 'running')",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if active_runs == 0 {
        sqlx::query(
            "UPDATE budgets SET status = 'cancelled', error = 'all runs stopped before confirmation', updated_at = now()
              WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Err(ApiError(StatusCode::CONFLICT, "all runs for this budget have already ended".into()));
    }

    let updated = sqlx::query(&format!(
        "UPDATE budgets
            SET status = 'ready', confirmed_by = $2, confirmed_at = now(), updated_at = now()
          WHERE id = $1
          RETURNING {BUDGET_COLS}"
    ))
    .bind(id)
    .bind(caller.user_id())
    .fetch_one(&mut *tx)
    .await?;
    let budget = row_to_budget(&updated);

    let _ = audit::append(
        &mut tx,
        org,
        NewRecord {
            actor: Actor::caller(&caller),
            event: "budget.confirmed",
            agent_id: None,
            target: format!("budget:{id}"),
            detail: format!("Confirmed ${:.2} OpenRouter budget on {}", (budget.cap_micros as f64) / 1_000_000.0, budget.worker_id),
            data: Investigate {
                what: format!("Confirmed ${:.2} OpenRouter budget ({} x ${:.2})", (budget.cap_micros as f64) / 1_000_000.0, budget.entry_slots_total, (budget.entry_cap_micros as f64) / 1_000_000.0),
                agent: "opencode".into(),
                owner: budget.worker_id.clone(),
                decided_by: Actor::caller(&caller).name,
                outcome: "ready".into(),
                ..Default::default()
            },
        },
    )
    .await?;

    tx.commit().await?;
    state.claims.signal(org);
    state.inbox.signal(org);
    Ok(Json(budget))
}

async fn cancel_budget(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Budget>, ApiError> {
    if !caller.is_full() {
        return Err(ApiError(StatusCode::FORBIDDEN, "full session required to cancel a budget".into()));
    }
    let org = caller.org_id();
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(&format!(
        "SELECT {BUDGET_COLS} FROM budgets WHERE id = $1 AND org_id = $2 FOR UPDATE"
    ))
    .bind(id)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Err(ApiError(StatusCode::NOT_FOUND, "budget not found".into()));
    };
    let budget = row_to_budget(&r);
    if budget.created_by != caller.user_id() && !caller.is_owner() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only the budget creator or org owner can cancel it".into()));
    }
    if budget.status.is_terminal() {
        tx.commit().await?;
        return Ok(Json(budget));
    }

    let updated = sqlx::query(&format!(
        "UPDATE budgets SET status = 'cancelled', error = 'cancelled by user', updated_at = now()
          WHERE id = $1 RETURNING {BUDGET_COLS}"
    ))
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let budget = row_to_budget(&updated);

    halt_budget_runs_tx(&mut tx, id, "stopped", "budget cancelled", true).await?;

    let _ = audit::append(
        &mut tx,
        org,
        NewRecord {
            actor: Actor::caller(&caller),
            event: "budget.cancelled",
            agent_id: None,
            target: format!("budget:{id}"),
            detail: "Cancelled OpenRouter budget".into(),
            data: Investigate {
                what: format!("Cancelled OpenRouter budget {id}"),
                agent: "opencode".into(),
                owner: budget.worker_id.clone(),
                decided_by: Actor::caller(&caller).name,
                outcome: "cancelled".into(),
                ..Default::default()
            },
        },
    )
    .await?;

    tx.commit().await?;
    state.claims.signal(org);
    state.inbox.signal(org);
    Ok(Json(budget))
}

async fn recheck_budget(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Budget>, ApiError> {
    if !caller.is_full() {
        return Err(ApiError(StatusCode::FORBIDDEN, "full session required to recheck a budget".into()));
    }
    let org = caller.org_id();
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(&format!(
        "SELECT {BUDGET_COLS} FROM budgets WHERE id = $1 AND org_id = $2 FOR UPDATE"
    ))
    .bind(id)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Err(ApiError(StatusCode::NOT_FOUND, "budget not found".into()));
    };
    let budget = row_to_budget(&r);
    if budget.created_by != caller.user_id() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only the budget creator can recheck balance".into()));
    }
    if budget.status != BudgetStatus::InsufficientBalance {
        return Err(ApiError(
            StatusCode::CONFLICT,
            format!("cannot recheck balance in status '{}'", budget.status.as_str()),
        ));
    }

    let updated = sqlx::query(&format!(
        "UPDATE budgets
            SET status = 'preparing',
                prepare_dispatched_at = NULL,
                error = NULL,
                expires_at = GREATEST(expires_at, now() + interval '1 hour'),
                updated_at = now()
          WHERE id = $1
          RETURNING {BUDGET_COLS}"
    ))
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let budget = row_to_budget(&updated);

    tx.commit().await?;
    state.claims.signal(org);
    state.inbox.signal(org);
    Ok(Json(budget))
}

// ---- Worker endpoints ----

async fn worker_prepared(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Json(req): Json<BudgetPreparedRequest>,
) -> Result<StatusCode, ApiError> {
    let auth = auth
        .for_machine(&state.pool, &req.worker_id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "this token doesn't belong to that machine".into()))?;
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(
        "SELECT org_id, worker_id, cap_micros, status FROM budgets WHERE id = $1 AND org_id = ANY($2) FOR UPDATE",
    )
    .bind(id)
    .bind(&auth.orgs)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Err(ApiError(StatusCode::NOT_FOUND, "budget not found".into()));
    };
    let org: Uuid = r.get("org_id");
    let worker_id: String = r.get("worker_id");
    let cap_micros: i64 = r.get("cap_micros");
    let status_s: String = r.get("status");
    if worker_id != req.worker_id {
        return Err(ApiError(StatusCode::FORBIDDEN, "worker does not own this budget".into()));
    }
    if status_s != "preparing" {
        tx.commit().await?;
        return Ok(StatusCode::NO_CONTENT);
    }

    if let Some(err) = req.error {
        sqlx::query(
            "UPDATE budgets SET status = 'failed', error = $2, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(&err)
        .execute(&mut *tx)
        .await?;
        halt_budget_runs_tx(&mut tx, id, "failed", &format!("budget failed: {err}"), false).await?;
    } else if let Some(bal) = req.openrouter_balance_micros {
        let next = if bal >= cap_micros {
            "awaiting_confirmation"
        } else {
            "insufficient_balance"
        };
        sqlx::query(
            "UPDATE budgets
                SET status = $2, openrouter_balance_micros = $3, error = NULL, updated_at = now()
              WHERE id = $1",
        )
        .bind(id)
        .bind(next)
        .bind(bal)
        .execute(&mut *tx)
        .await?;
    } else {
        return Err(ApiError(StatusCode::BAD_REQUEST, "either openrouter_balance_micros or error is required".into()));
    }

    tx.commit().await?;
    state.inbox.signal(org);
    Ok(StatusCode::NO_CONTENT)
}

async fn worker_synced(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Json(req): Json<BudgetSyncedRequest>,
) -> Result<StatusCode, ApiError> {
    let auth = auth
        .for_machine(&state.pool, &req.worker_id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "this token doesn't belong to that machine".into()))?;
    sqlx::query(
        "UPDATE budgets
            SET worker_synced_status = $3, updated_at = now()
          WHERE id = $1 AND org_id = ANY($2) AND worker_id = $4",
    )
    .bind(id)
    .bind(&auth.orgs)
    .bind(req.status.as_str())
    .bind(&req.worker_id)
    .execute(&state.pool)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn worker_budget_spend(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(run_id): Path<Uuid>,
    Json(req): Json<BudgetSpendRequest>,
) -> Result<StatusCode, ApiError> {
    if req.limit_micros <= 0 || req.billed_micros < 0 || req.key_hash.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "invalid spend report".into()));
    }
    let auth = auth
        .for_machine(&state.pool, &req.worker_id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "this token doesn't belong to that machine".into()))?;
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(
        "SELECT org_id, worker_id, cap_micros, status FROM budgets WHERE id = $1 AND org_id = ANY($2) FOR UPDATE",
    )
    .bind(req.budget_id)
    .bind(&auth.orgs)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        return Err(ApiError(StatusCode::NOT_FOUND, "budget not found".into()));
    };
    let org: Uuid = r.get("org_id");
    let worker_id: String = r.get("worker_id");
    let cap_micros: i64 = r.get("cap_micros");
    let status_s: String = r.get("status");
    if worker_id != req.worker_id {
        return Err(ApiError(StatusCode::FORBIDDEN, "worker does not own this budget".into()));
    }

    // Verify run exists and belongs to this budget/org BEFORE writing budget_key_spends.
    // Lock the run row (FOR NO KEY UPDATE) while already holding budgets FOR UPDATE to enforce
    // strict budgets -> runs -> run_usage lock ordering and serialize against concurrent finish_run.
    let run_row = sqlx::query(
        "SELECT parent_id, agent, model, worker_id, repo, created_by, budget_id
           FROM runs WHERE id = $1 AND org_id = $2 FOR NO KEY UPDATE",
    )
    .bind(run_id)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(rr) = run_row else {
        return Err(ApiError(StatusCode::NOT_FOUND, "run not found".into()));
    };
    let run_budget_id: Option<Uuid> = rr.get("budget_id");
    if run_budget_id != Some(req.budget_id) {
        return Err(ApiError(StatusCode::FORBIDDEN, "run does not belong to this budget".into()));
    }

    // Idempotent per-key spend upsert (keyed on (budget_id, key_hash)).
    sqlx::query(
        "INSERT INTO budget_key_spends
             (org_id, budget_id, run_id, key_hash, key_name, limit_micros, billed_micros, revoked_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $8 THEN now() ELSE NULL END)
         ON CONFLICT (budget_id, key_hash) DO UPDATE SET
             billed_micros = GREATEST(budget_key_spends.billed_micros, EXCLUDED.billed_micros),
             revoked_at = COALESCE(budget_key_spends.revoked_at, EXCLUDED.revoked_at),
             updated_at = now()",
    )
    .bind(org)
    .bind(req.budget_id)
    .bind(run_id)
    .bind(&req.key_hash)
    .bind(&req.key_name)
    .bind(req.limit_micros)
    .bind(req.billed_micros)
    .bind(req.revoked)
    .execute(&mut *tx)
    .await?;

    // Recompute authoritative spent_micros from all key spend rows for this budget.
    let spent_micros: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(billed_micros), 0)::bigint FROM budget_key_spends WHERE budget_id = $1",
    )
    .bind(req.budget_id)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query("UPDATE budgets SET spent_micros = $2, updated_at = now() WHERE id = $1")
        .bind(req.budget_id)
        .bind(spent_micros)
        .execute(&mut *tx)
        .await?;

    // Whole-budget exhaustion (Note #3): ONLY when cumulative budget spent_micros >= cap_micros.
    // A single run hitting its own entry_cap_micros does NOT fail other queued entries!
    // Run before writing run_usage so lock order remains strictly budgets -> runs -> run_usage.
    if status_s == "ready" && spent_micros >= cap_micros {
        sqlx::query(
            "UPDATE budgets SET status = 'exhausted', error = 'budget cap exhausted', updated_at = now()
              WHERE id = $1",
        )
        .bind(req.budget_id)
        .execute(&mut *tx)
        .await?;
        halt_budget_runs_tx(&mut tx, req.budget_id, "failed", "budget cap exhausted", false).await?;
    } else if status_s == "ready" {
        let _ = maybe_complete_budget_tx(&mut tx, req.budget_id).await?;
    }

    // Authoritative per-run billed USD derived from budget_key_spends (immune to out-of-order lower retries).
    let run_billed_micros: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(billed_micros), 0)::bigint FROM budget_key_spends WHERE budget_id = $1 AND run_id = $2",
    )
    .bind(req.budget_id)
    .bind(run_id)
    .fetch_one(&mut *tx)
    .await?;
    let billed_usd = (run_billed_micros as f64) / 1_000_000.0;
    let thread_id: Uuid = rr.get::<Option<Uuid>, _>("parent_id").unwrap_or(run_id);
    let agent: String = rr.get("agent");
    let raw_model: String = rr.get("model");
    let model = if raw_model.trim().is_empty() { agent.clone() } else { raw_model };
    let run_worker: Option<String> = rr.get("worker_id");
    let repo: String = rr.get("repo");
    let created_by: Option<Uuid> = rr.get("created_by");
    // Zero out cost_usd on any other model rows for this run_id so delayed budget-spend never double-counts.
    sqlx::query(
        "UPDATE run_usage SET cost_usd = 0 WHERE run_id = $1 AND model <> $2",
    )
    .bind(run_id)
    .bind(&model)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO run_usage (org_id, run_id, thread_id, agent, model, worker_id, repo, created_by, cost_usd, cost_source)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'openrouter_key')
         ON CONFLICT (run_id, model) DO UPDATE SET
             cost_usd = EXCLUDED.cost_usd,
             cost_source = 'openrouter_key',
             recorded_at = now()",
    )
    .bind(org)
    .bind(run_id)
    .bind(thread_id)
    .bind(&agent)
    .bind(&model)
    .bind(run_worker.as_deref().unwrap_or(&req.worker_id))
    .bind(&repo)
    .bind(created_by)
    .bind(billed_usd)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    state.claims.signal(org);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_split_caps_without_and_with_judge() {
        // $10.00 across 4 entries, no OpenRouter judge -> $2.50 each.
        let (e, j) = split_budget_caps(10_000_000, 4, 0).unwrap();
        assert_eq!(e, 2_500_000);
        assert_eq!(j, 0);

        // $10.00 across 3 entries + 3 judge slots (15% judge pool = $1.50 -> $0.50/judge, $8.50/3 = $2.833333/entry).
        let (e, j) = split_budget_caps(10_000_000, 3, 3).unwrap();
        assert_eq!(j, 500_000);
        assert_eq!(e, 2_833_333);
        assert!(e * 3 + j * 3 <= 10_000_000);

        // Too small (< $0.10 per entry) rejected.
        assert!(split_budget_caps(200_000, 3, 0).is_err());
    }
}
