//! Signing an agent in on a machine from the page.
//!
//! The machine's owner asks (`POST /v1/workers/:id/sign-in`); the worker picks the job up on
//! its next claim or heartbeat and runs the agent's own sign-in command in a pseudo-terminal.
//! It relays the sign-in link the CLI prints, and asks for the code if the CLI wants one; the
//! page shows the link and a field for the code, and the worker types the code in.
//!
//! The link and the code are sensitive. They live only in memory here, only for the person
//! who asked, and are dropped as soon as the flow ends. Nothing about them is logged.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sidefleet_core::{Agent, SignInControl, SignInJob, SignInMode, SignInUpdate};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::auth::{Caller, WorkerAuth};
use crate::AppState;

/// A sign-in nobody finished is given up after this long.
const LIMIT: Duration = Duration::from_secs(6 * 60);
/// Finished ones are forgotten after this long.
const KEEP: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
struct Session {
    org: Uuid,
    worker_id: String,
    machine: String,
    agent: Agent,
    mode: SignInMode,
    /// Who asked: only they see the link and send the code (nil for the developer key).
    by: Uuid,
    /// Their login, which a one-year token is saved under on the machine.
    by_login: Option<String>,
    started: Instant,
    taken: bool,
    state: String,
    link: Option<String>,
    user_code: Option<String>,
    /// The code the person pasted, until the worker takes it.
    code: Option<String>,
    cancelled: bool,
    message: Option<String>,
    resumed: i64,
    /// After a sign-out: whether the agent is still signed in with its own login.
    signed_in: Option<bool>,
}

impl Session {
    fn finished(&self) -> bool {
        matches!(self.state.as_str(), "done" | "failed")
    }

    /// End it: the link and any code are dropped.
    fn end(&mut self, state: &str, message: Option<String>) {
        self.state = state.into();
        self.message = message;
        self.link = None;
        self.user_code = None;
        self.code = None;
    }
}

/// The sign-ins in progress, in memory only.
#[derive(Clone, Default)]
pub struct SignIns {
    inner: Arc<Mutex<HashMap<Uuid, Session>>>,
}

impl SignIns {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<Uuid, Session>) -> T) -> T {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Give up on stale ones and forget old ones.
        for s in map.values_mut() {
            if !s.finished() && s.started.elapsed() > LIMIT {
                s.end("failed", Some("Nobody finished signing in within 5 minutes.".into()));
            }
        }
        map.retain(|_, s| s.started.elapsed() < KEEP);
        f(&mut map)
    }

    /// Hand the worker `worker_id` its new sign-in jobs (in any of `orgs`), once.
    pub fn take_jobs(&self, orgs: &[Uuid], worker_id: &str) -> Vec<SignInJob> {
        self.with(|m| {
            m.iter_mut()
                .filter(|(_, s)| !s.taken && !s.finished() && s.worker_id == worker_id && orgs.contains(&s.org))
                .map(|(id, s)| {
                    s.taken = true;
                    s.state = "starting".into();
                    SignInJob { id: *id, agent: s.agent, mode: s.mode, by: s.by_login.clone() }
                })
                .collect()
        })
    }

    pub fn has_jobs(&self, orgs: &[Uuid], worker_id: &str) -> bool {
        self.with(|m| m.values().any(|s| !s.taken && !s.finished() && s.worker_id == worker_id && orgs.contains(&s.org)))
    }
}

fn err(status: StatusCode, msg: &str) -> Response {
    crate::request_log::error_response(status, msg)
}

fn db_err(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "database error");
    err(StatusCode::INTERNAL_SERVER_ERROR, "database error")
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/workers/{id}/sign-in", post(start))
        .route("/v1/sign-ins/{id}", get(status))
        .route("/v1/sign-ins/{id}/code", post(code))
        .route("/v1/sign-ins/{id}/cancel", post(cancel))
}

pub fn worker_router() -> Router<AppState> {
    Router::new().route("/v1/worker/sign-ins/{id}", get(control).post(update))
}

fn viewer(caller: &Caller) -> Uuid {
    caller.user_id().unwrap_or(Uuid::nil())
}

/// What the page sees of a sign-in: the link and code only while it is going.
fn view(id: Uuid, s: &Session) -> Value {
    json!({
        "id": id, "agent": s.agent, "mode": s.mode, "machine": s.machine, "worker_id": s.worker_id, "state": s.state,
        "link": s.link, "user_code": s.user_code, "message": s.message, "resumed": s.resumed, "signed_in": s.signed_in,
        "manual": if s.mode == SignInMode::LongLived { "claude setup-token" } else { s.agent.sign_in_command() },
    })
}

#[derive(Deserialize)]
struct StartBody {
    agent: Agent,
    /// `login` (the default), or for Claude Code `long_lived` (a one-year token saved on the
    /// machine) or `sign_out` (remove that token).
    #[serde(default)]
    mode: SignInMode,
}

/// The machine's owner asks it to sign `agent` in. On a machine with no owner (connected
/// with a static or org token), an org owner may.
async fn start(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(worker_id): Path<String>, Json(body): Json<StartBody>) -> Response {
    let row = match sqlx::query("SELECT display_name, owner_id, capabilities FROM workers WHERE org_id = $1 AND id = $2")
        .bind(caller.org_id())
        .bind(&worker_id)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return err(StatusCode::NOT_FOUND, "machine not found"),
        Err(e) => return db_err(e),
    };
    let owner: Option<Uuid> = row.get("owner_id");
    let mine = match owner {
        Some(o) => caller.user_id() == Some(o),
        None => caller.is_owner(),
    };
    if !mine || caller.token.is_some() {
        return err(StatusCode::FORBIDDEN, "only the machine's owner can sign its agents in");
    }
    let caps: Value = row.get("capabilities");
    if caps["agents"].get(body.agent.as_str()).is_none() {
        return err(StatusCode::BAD_REQUEST, "that agent isn't installed on this machine");
    }
    if caps["can_sign_in"].as_bool() != Some(true) {
        return err(StatusCode::CONFLICT, "this machine's Sidefleet is too old to sign agents in; update it, or sign in on the machine");
    }
    if body.agent == Agent::Opencode {
        return err(StatusCode::BAD_REQUEST, "opencode can't be signed in from the page; run `opencode auth login` on the machine");
    }
    if body.mode != SignInMode::Login {
        if body.agent != Agent::Claude {
            return err(StatusCode::BAD_REQUEST, "only Claude Code has a one-year sign-in");
        }
        if caps["can_keep_signed_in"].as_bool() != Some(true) {
            return err(StatusCode::CONFLICT, "this machine's Sidefleet is too old for a one-year sign-in; update it, or run `claude setup-token` on the machine");
        }
    }
    let id = Uuid::new_v4();
    let machine: String = row.get("display_name");
    let session = Session {
        org: caller.org_id(),
        worker_id: worker_id.clone(),
        machine,
        agent: body.agent,
        mode: body.mode,
        by: viewer(&caller),
        by_login: caller.user.as_ref().map(|u| u.login.clone()),
        started: Instant::now(),
        taken: false,
        state: "waiting".into(),
        link: None,
        user_code: None,
        code: None,
        cancelled: false,
        message: None,
        resumed: 0,
        signed_in: None,
    };
    let v = view(id, &session);
    state.sign_ins.with(|m| {
        // One at a time per machine and agent: a new ask replaces one not yet started.
        m.retain(|_, s| !(s.worker_id == worker_id && s.agent == body.agent && !s.taken && !s.finished()));
        m.insert(id, session);
    });
    // Wake the machine's held claim, so it starts at once.
    state.claims.signal(caller.org_id());
    tracing::info!(worker = %worker_id, agent = %body.agent, mode = body.mode.as_str(), "sign-in asked for");
    (StatusCode::CREATED, Json(v)).into_response()
}

async fn status(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Response {
    match state.sign_ins.with(|m| m.get(&id).filter(|s| s.org == caller.org_id() && s.by == viewer(&caller)).map(|s| view(id, s))) {
        Some(v) => Json(v).into_response(),
        None => err(StatusCode::NOT_FOUND, "sign-in not found"),
    }
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

async fn code(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(body): Json<CodeBody>) -> Response {
    let code = body.code.trim().to_string();
    if code.is_empty() || code.len() > 500 || code.contains(['\n', '\r']) {
        return err(StatusCode::BAD_REQUEST, "paste the code the sign-in page shows");
    }
    let v = state.sign_ins.with(|m| {
        let s = m.get_mut(&id).filter(|s| s.org == caller.org_id() && s.by == viewer(&caller))?;
        if s.finished() {
            return Some(Err(()));
        }
        s.code = Some(code);
        s.state = "working".into();
        Some(Ok(view(id, s)))
    });
    match v {
        Some(Ok(v)) => Json(v).into_response(),
        Some(Err(())) => err(StatusCode::CONFLICT, "this sign-in has ended; start another"),
        None => err(StatusCode::NOT_FOUND, "sign-in not found"),
    }
}

async fn cancel(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Response {
    let v = state.sign_ins.with(|m| {
        let s = m.get_mut(&id).filter(|s| s.org == caller.org_id() && s.by == viewer(&caller))?;
        s.cancelled = true;
        if !s.taken {
            s.end("failed", Some("Cancelled.".into()));
        }
        Some(view(id, s))
    });
    match v {
        Some(v) => Json(v).into_response(),
        None => err(StatusCode::NOT_FOUND, "sign-in not found"),
    }
}

#[derive(Deserialize)]
struct WorkerQuery {
    worker_id: String,
}

fn owned_by(s: &Session, auth: &WorkerAuth, worker_id: &str) -> bool {
    s.worker_id == worker_id && auth.orgs.contains(&s.org)
}

/// The worker reads back a pasted code (once) or a cancel.
async fn control(State(state): State<AppState>, Extension(auth): Extension<WorkerAuth>, Path(id): Path<Uuid>, Query(q): Query<WorkerQuery>) -> Response {
    // Only the orgs where it is this machine: a teammate can hold the same id in another.
    let auth = match auth.for_machine(&state.pool, &q.worker_id).await {
        Ok(Some(a)) => a,
        Ok(None) => return err(StatusCode::FORBIDDEN, "this token doesn't belong to that machine"),
        Err(e) => return db_err(e),
    };
    match state.sign_ins.with(|m| m.get_mut(&id).filter(|s| owned_by(s, &auth, &q.worker_id)).map(|s| SignInControl { code: s.code.take(), cancelled: s.cancelled || s.finished() })) {
        Some(c) => Json(c).into_response(),
        None => Json(SignInControl { code: None, cancelled: true }).into_response(),
    }
}

/// The worker says how the sign-in is going. When it worked, the agent's signed-out mark
/// goes and its queued tasks can start again.
async fn update(State(state): State<AppState>, Extension(auth): Extension<WorkerAuth>, Path(id): Path<Uuid>, Query(q): Query<WorkerQuery>, Json(u): Json<SignInUpdate>) -> Response {
    // Only the orgs where it is this machine: a teammate can hold the same id in another.
    let auth = match auth.for_machine(&state.pool, &q.worker_id).await {
        Ok(Some(a)) => a,
        Ok(None) => return err(StatusCode::FORBIDDEN, "this token doesn't belong to that machine"),
        Err(e) => return db_err(e),
    };
    let Some(session) = state.sign_ins.with(|m| m.get(&id).filter(|s| owned_by(s, &auth, &q.worker_id)).cloned()) else {
        return err(StatusCode::NOT_FOUND, "sign-in not found");
    };
    let mut resumed = 0;
    // Removing a one-year token signs nothing in: the mark stays as the machine reports it.
    if u.state == "done" && session.mode != SignInMode::SignOut {
        match signed_in_again(&state.pool, &auth.orgs, &q.worker_id, session.agent).await {
            Ok(n) => resumed = n,
            Err(e) => return db_err(e),
        }
        for org in &auth.orgs {
            state.claims.signal(*org);
            state.inbox.signal(*org);
        }
        tracing::info!(worker = %q.worker_id, agent = %session.agent, mode = session.mode.as_str(), resumed, "signed in again from the page");
    }
    state.sign_ins.with(|m| {
        let Some(s) = m.get_mut(&id) else { return };
        match u.state.as_str() {
            "link" => {
                s.state = "link".into();
                s.link = u.link.clone().filter(|l| l.starts_with("https://") && l.len() < 4000);
                s.user_code = u.user_code.clone().filter(|c| c.len() < 100);
            }
            "needs_code" => s.state = "needs_code".into(),
            "working" => s.state = "working".into(),
            "done" => {
                s.end("done", None);
                s.resumed = resumed;
                s.signed_in = u.signed_in;
            }
            _ => s.end("failed", u.message.clone().map(|m| m.chars().take(300).collect())),
        }
    });
    StatusCode::NO_CONTENT.into_response()
}

/// Clear `agent`'s signed-out mark on the machine in every org it serves, and count the
/// tasks that waited for it.
pub async fn signed_in_again(pool: &PgPool, orgs: &[Uuid], worker_id: &str, agent: Agent) -> sqlx::Result<i64> {
    sqlx::query(
        "UPDATE workers SET capabilities = jsonb_set(capabilities, '{signed_out}',
                COALESCE((SELECT jsonb_agg(e) FROM jsonb_array_elements(capabilities->'signed_out') e WHERE e->>'agent' <> $3), '[]'::jsonb))
          WHERE id = $1 AND org_id = ANY($2) AND capabilities ? 'signed_out'",
    )
    .bind(worker_id)
    .bind(orgs)
    .bind(agent.as_str())
    .execute(pool)
    .await?;
    waiting_for(pool, orgs, agent).await
}

/// Tasks for `agent` queued because a machine's sign-in expired.
pub async fn waiting_for(pool: &PgPool, orgs: &[Uuid], agent: Agent) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM runs r
          WHERE r.org_id = ANY($1) AND r.status = 'queued' AND r.agent = $2
            AND (SELECT e.payload->>'reason' FROM run_events e WHERE e.run_id = r.id AND e.kind = 'status' ORDER BY e.seq DESC LIMIT 1) = 'signed out'",
    )
    .bind(orgs)
    .bind(agent.as_str())
    .fetch_one(pool)
    .await
}
