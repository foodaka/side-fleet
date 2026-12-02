//! The agent control plane: the agent inventory, activity, policies checked at the
//! tool-call boundary, approvals, a tamper-evident audit log and suspension.
//! See docs/API.md ("Control plane").
//!
//! Every query is scoped to the caller's org. Reads are open to members; policies,
//! suspension and reactivation need an org owner; approvals are decided by an org owner
//! or the agent's owner.

pub mod activity;
pub mod agents;
pub mod audit;
pub mod gateway;
pub mod mode;
pub mod policies;

use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sidefleet_core::redact_tool_input;
use uuid::Uuid;

use self::agents::{AgentInput, AgentRow, ReactivateOutcome, RegisterError, SuspendOutcome, SuspendRequest};
use self::audit::{Actor, Investigate, NewRecord};
use self::policies::PolicyInput;
use crate::approvals::DecideOutcome;
use crate::auth::Caller;
use crate::AppState;

pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        crate::request_log::error_response(self.0, self.1)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "database error");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "database error".into())
    }
}

impl From<RegisterError> for ApiError {
    fn from(e: RegisterError) -> Self {
        match e {
            RegisterError::Bad(m) => ApiError(StatusCode::BAD_REQUEST, m),
            RegisterError::Db(e) => e.into(),
        }
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

fn owners_only(caller: &Caller, what: &str) -> ApiResult<()> {
    if caller.is_owner() {
        Ok(())
    } else {
        Err(ApiError(StatusCode::FORBIDDEN, format!("only org owners can {what}")))
    }
}

async fn agent_or_404(state: &AppState, caller: &Caller, id: Uuid) -> ApiResult<AgentRow> {
    agents::get(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "agent not found".into()))
}

/// Developer routes (behind `require_dev`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/agents", get(list_agents).post(register_agent))
        .route("/v1/agents/{id}", get(get_agent).patch(update_agent))
        .route("/v1/agents/{id}/claim", post(claim_agent))
        .route("/v1/agents/{id}/suspend", post(suspend_agent))
        .route("/v1/agents/{id}/reactivate", post(reactivate_agent))
        .route("/v1/agents/{id}/key", post(reissue_key))
        .route("/v1/activity", get(list_activity))
        .route("/v1/policies", get(list_policies).post(create_policy))
        .route("/v1/policies/{id}", axum::routing::patch(update_policy).delete(delete_policy))
        .route("/v1/policy/evaluate", post(evaluate_policy))
        .route("/v1/approvals", get(list_approvals))
        .route("/v1/approvals/{id}/approve", post(approve))
        .route("/v1/approvals/{id}/reject", post(reject))
        .route("/v1/audit", get(list_audit))
        .route("/v1/audit/verify", get(verify_audit))
        .route("/v1/audit/export", get(export_audit))
        .route("/v1/control/summary", get(summary))
        .route("/v1/control/mode", get(get_mode).put(put_mode))
        .route("/v1/control/insight", get(insight))
        .route("/v1/approvals/{id}/always", post(always_allow))
}

// ---- enforcement mode ----

async fn get_mode(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Json<Value>> {
    Ok(Json(mode::state(&state.pool, caller.org_id()).await?))
}

#[derive(Deserialize)]
struct ModeBody {
    mode: String,
}

async fn put_mode(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(body): Json<ModeBody>) -> ApiResult<Json<Value>> {
    owners_only(&caller, "change the enforcement mode")?;
    let m = mode::Mode::parse(body.mode.trim()).ok_or_else(|| bad(format!("mode must be one of {}", mode::MODES.join(", "))))?;
    let skipped = mode::set(&state.pool, caller.org_id(), m, &Actor::caller(&caller)).await?;
    tracing::info!(org = %caller.org_id(), mode = m.as_str(), "enforcement mode set");
    let mut v = mode::state(&state.pool, caller.org_id()).await?;
    v["skipped"] = json!(skipped.iter().map(|p| json!({"id": p.id, "name": p.name})).collect::<Vec<_>>());
    Ok(Json(v))
}

async fn insight(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Json<Value>> {
    Ok(Json(mode::insight(&state.pool, caller.org_id()).await?))
}

#[derive(Deserialize)]
struct AlwaysBody {
    scope: String,
}

/// "Always allow": approve a held call once and add a narrow policy so the same action
/// goes ahead from now on, for tasks in this repo or for this agent.
async fn always_allow(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(body): Json<AlwaysBody>) -> ApiResult<Json<Value>> {
    if !caller.is_full() {
        return Err(ApiError(StatusCode::FORBIDDEN, "deciding approvals needs an API token with the full scope".into()));
    }
    let a = crate::approvals::get_org(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "approval not found".into()))?;
    if !a.decidable_by(caller.user_id(), caller.is_owner()) {
        return Err(ApiError(StatusCode::FORBIDDEN, "only org owners and the agent's owner can decide this approval".into()));
    }
    if a.status != sidefleet_core::ApprovalStatus::Pending {
        return Err(ApiError(StatusCode::CONFLICT, format!("this approval was already {}", a.status.as_str())));
    }
    // An "Ask me" prompt is a person's call on one tool call, not something to make a rule of.
    if a.kind != "policy" {
        return Err(bad("only a call a policy held can be allowed for good; approve it once instead"));
    }
    // Adding a rule is changing policy: org owners may scope it to a repo, and the agent's owner
    // only to their own agent.
    if !caller.is_owner() && (body.scope != "agent" || a.agent_owner.is_none() || a.agent_owner != caller.user_id()) {
        return Err(ApiError(StatusCode::FORBIDDEN, "only org owners can allow an action for a whole repo; the agent's owner can allow it for their agent".into()));
    }
    let (scope, applies_to, label) = match body.scope.as_str() {
        "repo" => {
            // The task's repo, never the one the agent says it is in.
            let repo = match a.run_id {
                Some(run) => crate::db::get_run(&state.pool, caller.org_id(), run).await?.map(|r| r.repo).filter(|r| !r.is_empty()),
                None => None,
            };
            let repo = repo.ok_or_else(|| bad("this action wasn't made in a task's repo; allow it for the agent instead"))?;
            // The rule matches the full repo id; people read it as owner/name.
            let label = format!("in {}", crate::mcp::repo_label(&repo));
            ("repo", repo, label)
        }
        "agent" => {
            let agent = a.agent.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str).map(str::to_string).ok_or_else(|| bad("this approval has no agent"))?;
            let name = a.agent.as_ref().and_then(|v| v.get("name")).and_then(Value::as_str).unwrap_or("this agent").to_string();
            ("agent", agent, format!("for {name}"))
        }
        _ => return Err(bad("scope must be repo or agent")),
    };
    // Exactly this action: each part of it, as the gateway saw it, matched as a whole (`tool: =target`),
    // so a longer command or one with more chained onto it is still asked about.
    let input: Value = sqlx::query_scalar("SELECT input FROM approvals WHERE id = $1").bind(id).fetch_one(&state.pool).await?;
    let tools: Vec<String> = sidefleet_core::policy::classify(&a.tool_name, &input, None)
        .into_iter()
        .filter(|act| !act.target.trim().is_empty())
        .map(|act| format!("{}: ={}", act.tool, act.target.trim()))
        .collect();
    if tools.is_empty() {
        return Err(bad("there is no specific action here to allow; approve it once instead"));
    }
    // Patterns are kept to 300 characters: a longer one would be cut and never match.
    if tools.iter().any(|t| t.chars().count() > 300) {
        return Err(bad("this action is too long to save as a rule; approve it once instead"));
    }
    let held_priority: Option<i32> = match a.policy.as_ref().and_then(|p| p.get("id")).and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) {
        Some(pid) => policies::get(&state.pool, caller.org_id(), pid).await?.map(|p| p.priority),
        None => None,
    };
    let short: String = a.command.chars().take(60).collect();
    let actor = Actor::caller(&caller);
    let input = PolicyInput {
        name: Some(format!("Always allow {short} {label}")),
        description: Some(format!("Added from the task thread by {}: this exact action goes ahead without asking.", actor.name)),
        scope: Some(scope.into()),
        applies_to: Some(applies_to),
        tools: Some(tools),
        category: Some("Allowed from a task".into()),
        decision: Some("allow".into()),
        priority: Some(held_priority.map_or(9, |p| (p - 1).max(1))),
        active: Some(true),
        guidance: None,
    };
    let p = policies::merged(None, &input).map_err(bad)?;
    let saved = policies::insert(&state.pool, caller.org_id(), &p, &actor.name).await?;
    audit::append_now(
        &state.pool,
        caller.org_id(),
        policy_record(&actor, "policy.created", &saved, format!("Always allow {label}, from a held call"), format!("{} allowed a held action for good, {label}.", actor.name)),
    )
    .await?;
    match crate::approvals::decide_any(&state.pool, caller.org_id(), id, true, &actor, None).await? {
        DecideOutcome::Decided(a, ev) => {
            state.events.publish(ev);
            crate::chat_updates::approval_decided(&state, caller.org_id(), &a, caller.token);
        }
        DecideOutcome::DecidedDetached => {}
        DecideOutcome::Expired(_, ev) | DecideOutcome::RunEnded(_, ev) => ev.into_iter().for_each(|e| state.events.publish(e)),
        _ => {}
    }
    // Approvals lists how it was decided: this way, and by which rule.
    sqlx::query("UPDATE approvals SET message = $3 WHERE id = $1 AND org_id = $2 AND status = 'approved'")
        .bind(id)
        .bind(caller.org_id())
        .bind(crate::approvals::always_message(&saved.name))
        .execute(&state.pool)
        .await?;
    let after = crate::approvals::get_org(&state.pool, caller.org_id(), id).await?;
    Ok(Json(json!({"approval": after, "policy": saved})))
}

/// Custom agents' routes, with an agent key.
pub fn gateway_router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/v1/gateway/evaluate", post(gateway_evaluate))
        .route("/v1/gateway/approvals/{id}", get(gateway_poll))
        .route("/v1/gateway/events", post(gateway_event))
        .route_layer(middleware::from_fn_with_state(state, require_agent_key))
}

// ---- agents ----

async fn list_agents(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Json<Value>> {
    let rows = agents::list(&state.pool, caller.org_id()).await?;
    Ok(Json(json!(rows.iter().map(AgentRow::view).collect::<Vec<_>>())))
}

async fn register_agent(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(input): Json<AgentInput>) -> ApiResult<(StatusCode, Json<Value>)> {
    let (agent, key) = agents::register(&state.pool, caller.org_id(), &input, caller.user_id(), &Actor::caller(&caller)).await?;
    tracing::info!(agent = %agent.id, org = %caller.org_id(), "agent registered");
    Ok((StatusCode::CREATED, Json(json!({"agent": agent.view(), "key": key}))))
}

async fn get_agent(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let a = agent_or_404(&state, &caller, id).await?;
    Ok(Json(agents::detail(&state.pool, caller.org_id(), &a).await?))
}

fn may_manage(caller: &Caller, a: &AgentRow) -> bool {
    caller.is_owner() || (a.owner_id.is_some() && a.owner_id == caller.user_id())
}

async fn update_agent(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(input): Json<AgentInput>) -> ApiResult<Json<Value>> {
    let a = agent_or_404(&state, &caller, id).await?;
    if !may_manage(&caller, &a) {
        return Err(ApiError(StatusCode::FORBIDDEN, "only org owners and the agent's owner can change it".into()));
    }
    if (input.owner_id.is_some_and(|o| Some(o) != a.owner_id) || input.owner_name.is_some()) && !caller.is_owner() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only org owners can give an agent to someone else".into()));
    }
    let after = agents::update(&state.pool, caller.org_id(), &a, &input, &Actor::caller(&caller)).await?;
    Ok(Json(json!(after.view())))
}

/// What a claim with the developer key says: it isn't a person, so whoever holds it names themselves.
#[derive(Debug, Default, Deserialize)]
struct ClaimInput {
    name: Option<String>,
}

async fn claim_agent(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, body: Bytes) -> ApiResult<Json<Value>> {
    let a = agent_or_404(&state, &caller, id).await?;
    let claim: ClaimInput = if body.is_empty() { ClaimInput::default() } else { serde_json::from_slice(&body).map_err(|e| bad(format!("bad claim: {e}")))? };
    let input = match caller.user_id() {
        Some(me) => {
            if a.owner_login.is_some() && a.owner_id != Some(me) {
                return Err(ApiError(StatusCode::CONFLICT, "someone already owns this agent".into()));
            }
            // An agent found on a machine is that machine's owner's to claim (or an org owner's):
            // owning an agent means deciding what it may do on their machine.
            if a.source == "discovered" && !caller.is_owner() {
                let machine_owner = match &a.worker_id {
                    Some(w) => crate::db::worker_owner(&state.pool, caller.org_id(), w).await?,
                    None => None,
                };
                if machine_owner != Some(me) {
                    return Err(ApiError(StatusCode::FORBIDDEN, "only the machine's owner or an org owner can claim an agent on it".into()));
                }
            }
            AgentInput { owner_id: Some(me), ..Default::default() }
        }
        None => {
            let Some(name) = claim.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) else {
                return Err(bad("the developer key is not a person: say who you are with {\"name\": …}"));
            };
            if a.owner_login.as_deref().is_some_and(|o| o != name) {
                return Err(ApiError(StatusCode::CONFLICT, "someone already owns this agent".into()));
            }
            AgentInput { owner_name: Some(name), ..Default::default() }
        }
    };
    let after = agents::update(&state.pool, caller.org_id(), &a, &input, &Actor::caller(&caller)).await?;
    Ok(Json(json!(after.view())))
}

async fn suspend_agent(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(req): Json<SuspendRequest>) -> ApiResult<Json<Value>> {
    owners_only(&caller, "suspend agents")?;
    match agents::suspend(&state.pool, caller.org_id(), id, &req, &Actor::caller(&caller)).await? {
        SuspendOutcome::Suspended(a, incident, events) => {
            for ev in events {
                state.events.publish(ev);
            }
            state.inbox.signal(caller.org_id());
            tracing::warn!(agent = %id, org = %caller.org_id(), runs = incident.cancelled_runs, "agent suspended");
            Ok(Json(json!({"agent": a.view(), "incident": incident})))
        }
        SuspendOutcome::NotFound => Err(ApiError(StatusCode::NOT_FOUND, "agent not found".into())),
        SuspendOutcome::AlreadySuspended => Err(ApiError(StatusCode::CONFLICT, "this agent is already suspended".into())),
    }
}

async fn reactivate_agent(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    owners_only(&caller, "reactivate agents")?;
    match agents::reactivate(&state.pool, caller.org_id(), id, &Actor::caller(&caller)).await? {
        ReactivateOutcome::Reactivated(a) => {
            // Its machine may claim runs for it again.
            state.claims.signal(caller.org_id());
            Ok(Json(json!(a.view())))
        }
        ReactivateOutcome::NotFound => Err(ApiError(StatusCode::NOT_FOUND, "agent not found".into())),
        ReactivateOutcome::NotSuspended => Err(ApiError(StatusCode::CONFLICT, "this agent is not suspended".into())),
    }
}

async fn reissue_key(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let a = agent_or_404(&state, &caller, id).await?;
    if !may_manage(&caller, &a) {
        return Err(ApiError(StatusCode::FORBIDDEN, "only org owners and the agent's owner can issue its key".into()));
    }
    if a.source != "registered" {
        return Err(bad("agents Sidefleet runs don't use agent keys"));
    }
    if a.suspended() {
        return Err(ApiError(StatusCode::CONFLICT, "reactivate the agent before issuing a new key".into()));
    }
    let key = agents::reissue_key(&state.pool, caller.org_id(), &a, &Actor::caller(&caller)).await?;
    Ok(Json(json!({"key": key})))
}

// ---- activity ----

async fn list_activity(State(state): State<AppState>, Extension(caller): Extension<Caller>, Query(f): Query<activity::Filter>) -> ApiResult<Json<Value>> {
    let (events, counts) = activity::list(&state.pool, caller.org_id(), &f).await?;
    Ok(Json(json!({"events": events, "counts": counts})))
}

async fn summary(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Json<Value>> {
    for ev in crate::approvals::expire_overdue(&state.pool, caller.org_id()).await? {
        state.events.publish(ev);
    }
    Ok(Json(activity::summary(&state.pool, caller.org_id()).await?))
}

// ---- policies ----

async fn list_policies(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(policies::list(&state.pool, caller.org_id()).await?)))
}

fn policy_record(actor: &Actor, event: &'static str, p: &policies::Policy, detail: String, what: String) -> NewRecord {
    NewRecord {
        actor: actor.clone(),
        event,
        agent_id: if p.scope == "agent" { Uuid::parse_str(&p.applies_to).ok() } else { None },
        target: p.name.clone(),
        detail,
        data: Investigate {
            what,
            agent: match p.scope.as_str() {
                "team" => format!("Agents in team {}", p.applies_to),
                "agent" => format!("Agent {}", p.applies_to),
                _ => "Every agent".into(),
            },
            owner: "Not applicable".into(),
            permissions: if p.active { format!("{}: {}", if p.category.is_empty() { &p.name } else { &p.category }, policies::decision_label(&p.decision)) } else { "Falls back to the next matching policy".into() },
            policy: format!("{} ({})", p.name, p.scope_label()),
            approval: "Not applicable".into(),
            decided_by: actor.name.clone(),
            outcome: "Live from the next tool call".into(),
        },
    }
}

async fn create_policy(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(input): Json<PolicyInput>) -> ApiResult<(StatusCode, Json<Value>)> {
    owners_only(&caller, "change policies")?;
    let p = policies::merged(None, &input).map_err(bad)?;
    let actor = Actor::caller(&caller);
    let saved = policies::insert(&state.pool, caller.org_id(), &p, &actor.name).await?;
    let detail = format!("{} · priority {}", policies::decision_label(&saved.decision), saved.priority);
    audit::append_now(&state.pool, caller.org_id(), policy_record(&actor, "policy.created", &saved, detail, format!("{} created a policy.", actor.name))).await?;
    Ok((StatusCode::CREATED, Json(json!(saved))))
}

async fn update_policy(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(input): Json<PolicyInput>) -> ApiResult<Json<Value>> {
    owners_only(&caller, "change policies")?;
    let current = policies::get(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "policy not found".into()))?;
    let next = policies::merged(Some(&current), &input).map_err(bad)?;
    let actor = Actor::caller(&caller);
    let mut tx = state.pool.begin().await?;
    let saved = policies::update(&mut tx, caller.org_id(), &next, &actor.name).await?;
    let toggled = current.active != saved.active;
    let changes = policies::changes(&current, &saved);
    if toggled {
        let on = saved.active;
        let detail = format!("{} · {}", saved.scope_label(), policies::decision_label(&saved.decision));
        let what = format!("{} turned {} a policy.", actor.name, if on { "on" } else { "off" });
        audit::append(&mut tx, caller.org_id(), policy_record(&actor, if on { "policy.activated" } else { "policy.deactivated" }, &saved, detail, what)).await?;
    }
    if changes != "no changes" || !toggled {
        let what = format!("{} saved changes to a policy.", actor.name);
        audit::append(&mut tx, caller.org_id(), policy_record(&actor, "policy.updated", &saved, changes, what)).await?;
    }
    tx.commit().await?;
    Ok(Json(json!(saved)))
}

async fn delete_policy(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    owners_only(&caller, "change policies")?;
    let current = policies::get(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "policy not found".into()))?;
    if current.builtin {
        return Err(ApiError(StatusCode::CONFLICT, "the Default deny policy can be turned off but not deleted".into()));
    }
    let actor = Actor::caller(&caller);
    let mut tx = state.pool.begin().await?;
    sqlx::query("DELETE FROM policies WHERE org_id = $1 AND id = $2").bind(caller.org_id()).bind(id).execute(&mut *tx).await?;
    let mut rec = policy_record(&actor, "policy.deleted", &current, format!("{} · priority {}", policies::decision_label(&current.decision), current.priority), format!("{} deleted a policy.", actor.name));
    rec.data.permissions = "Falls back to the next matching policy".into();
    audit::append(&mut tx, caller.org_id(), rec).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The decision the gateway would make, without acting on it.
async fn evaluate_policy(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(req): Json<gateway::CheckRequest>) -> ApiResult<Json<Value>> {
    let agent = match req.agent_id {
        Some(id) => Some(agent_or_404(&state, &caller, id).await?),
        None => None,
    };
    let Some((tool, input)) = req.call() else { return Err(bad("send {tool, action} or {tool_name, input}")) };
    let input = redact_tool_input(&input, crate::approvals::MAX_INPUT_STRING_BYTES);
    let repo = req.repo.as_deref().map(str::trim).filter(|r| !r.is_empty());
    // The gateway's own evaluator, given what a task would give it: its agent and its repo.
    let e = gateway::evaluate_call(&state.pool, caller.org_id(), agent.as_ref(), repo, &tool, &input, req.workdir.as_deref()).await?;
    let mut out = gateway::evaluated_json(&e);
    // Rules a real task could meet that this check left out, for want of a repo or an agent.
    let unchecked: Vec<Value> = policies::list(&state.pool, caller.org_id())
        .await?
        .iter()
        .filter(|p| p.active && !p.applies(agent.as_ref(), repo))
        .filter(|p| (p.scope == "repo" && repo.is_none()) || (matches!(p.scope.as_str(), "agent" | "team") && agent.is_none()))
        .map(|p| json!({"id": p.id, "name": p.name, "priority": p.priority, "scope": p.scope, "applies_to": p.applies_to}))
        .collect();
    out["repo"] = json!(repo);
    out["agent_id"] = json!(agent.as_ref().map(|a| a.id));
    out["unchecked"] = json!(unchecked);
    Ok(Json(out))
}

// ---- approvals ----

#[derive(Deserialize)]
struct ApprovalsQuery {
    status: Option<String>,
}

async fn list_approvals(State(state): State<AppState>, Extension(caller): Extension<Caller>, Query(q): Query<ApprovalsQuery>) -> ApiResult<Json<Value>> {
    for ev in crate::approvals::expire_overdue(&state.pool, caller.org_id()).await? {
        state.events.publish(ev);
    }
    let mut list = crate::approvals::list_org(&state.pool, caller.org_id(), q.status.as_deref()).await?;
    for a in &mut list {
        a.can_decide = a.status == sidefleet_core::ApprovalStatus::Pending && a.decidable_by(caller.user_id(), caller.is_owner());
    }
    let (pending, resolved) = crate::approvals::counts(&state.pool, caller.org_id()).await?;
    Ok(Json(json!({"approvals": list, "counts": {"pending": pending, "resolved": resolved}})))
}

#[derive(Deserialize, Default)]
struct DecideBody {
    message: Option<String>,
}

async fn approve(state: State<AppState>, caller: Extension<Caller>, path: Path<Uuid>, body: axum::body::Bytes) -> ApiResult<Json<Value>> {
    decide(state, caller, path, body, true).await
}

async fn reject(state: State<AppState>, caller: Extension<Caller>, path: Path<Uuid>, body: axum::body::Bytes) -> ApiResult<Json<Value>> {
    decide(state, caller, path, body, false).await
}

async fn decide(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, body: axum::body::Bytes, approve: bool) -> ApiResult<Json<Value>> {
    if !caller.is_full() {
        return Err(ApiError(StatusCode::FORBIDDEN, "deciding approvals needs an API token with the full scope".into()));
    }
    let a = crate::approvals::get_org(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "approval not found".into()))?;
    if !a.decidable_by(caller.user_id(), caller.is_owner()) {
        return Err(ApiError(StatusCode::FORBIDDEN, "only org owners and the agent's owner can decide this approval".into()));
    }
    let req: DecideBody = if body.iter().all(u8::is_ascii_whitespace) { DecideBody::default() } else { serde_json::from_slice(&body).map_err(|e| bad(format!("invalid body: {e}")))? };
    let by = Actor::caller(&caller);
    let err = match crate::approvals::decide_any(&state.pool, caller.org_id(), id, approve, &by, req.message.as_deref()).await? {
        DecideOutcome::Decided(a, ev) => {
            state.events.publish(ev);
            crate::chat_updates::approval_decided(&state, caller.org_id(), &a, caller.token);
            None
        }
        DecideOutcome::DecidedDetached => None,
        DecideOutcome::NotFound => Some(ApiError(StatusCode::NOT_FOUND, "approval not found".into())),
        DecideOutcome::AlreadyDecided(x) => Some(ApiError(StatusCode::CONFLICT, format!("this approval was already {}", x.status.as_str()))),
        DecideOutcome::AlreadyDecidedDetached(s) => Some(ApiError(StatusCode::CONFLICT, format!("this approval was already {}", s.as_str()))),
        DecideOutcome::Expired(_, ev) => {
            ev.into_iter().for_each(|e| state.events.publish(e));
            Some(ApiError(StatusCode::GONE, "too late: the wait for a decision ran out and the action was denied".into()))
        }
        DecideOutcome::ExpiredDetached => Some(ApiError(StatusCode::GONE, "too late: the wait for a decision ran out and the action was denied".into())),
        DecideOutcome::RunEnded(_, ev) => {
            ev.into_iter().for_each(|e| state.events.publish(e));
            Some(ApiError(StatusCode::CONFLICT, "the run is no longer running".into()))
        }
    };
    if let Some(e) = err {
        return Err(e);
    }
    tracing::info!(approval = %id, approved = approve, "approval decided");
    let mut after = crate::approvals::get_org(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "approval not found".into()))?;
    after.can_decide = false;
    Ok(Json(json!(after)))
}

// ---- audit ----

async fn list_audit(State(state): State<AppState>, Extension(caller): Extension<Caller>, Query(f): Query<audit::Filter>) -> ApiResult<Json<Value>> {
    let (records, total) = audit::list(&state.pool, caller.org_id(), &f).await?;
    Ok(Json(json!({"records": records, "total": total})))
}

async fn verify_audit(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(audit::verify(&state.pool, caller.org_id()).await?)))
}

#[derive(Deserialize)]
struct ExportQuery {
    format: Option<String>,
    #[serde(flatten)]
    filter: audit::Filter,
}

async fn export_audit(State(state): State<AppState>, Extension(caller): Extension<Caller>, Query(q): Query<ExportQuery>) -> ApiResult<Response> {
    let records = audit::export(&state.pool, caller.org_id(), &q.filter).await?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let (body, mime, ext) = match q.format.as_deref().unwrap_or("jsonl") {
        "csv" => (audit::to_csv(&records), "text/csv; charset=utf-8", "csv"),
        "jsonl" | "json" => (audit::to_jsonl(&records), "application/x-ndjson", "jsonl"),
        _ => return Err(bad("format must be csv or jsonl")),
    };
    Ok((
        [(header::CONTENT_TYPE, mime.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"sidefleet-audit-{stamp}.{ext}\""))],
        body,
    )
        .into_response())
}

// ---- the gateway, for custom agents ----

/// Gateway routes: `Bearer sfk_…`, an agent key. Puts the [`AgentRow`] in the request.
async fn require_agent_key(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let key = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::trim).map(str::to_owned);
    let Some(key) = key.filter(|k| k.starts_with(agents::AGENT_KEY_PREFIX)) else {
        return ApiError(StatusCode::UNAUTHORIZED, "missing or invalid agent key".into()).into_response();
    };
    match agents::by_key(&state.pool, &key).await {
        Ok(Some(a)) => {
            crate::request_log::record_caller(a.org_id, None);
            req.extensions_mut().insert(a);
            next.run(req).await
        }
        Ok(None) => ApiError(StatusCode::UNAUTHORIZED, "missing or invalid agent key".into()).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

async fn gateway_evaluate(State(state): State<AppState>, Extension(agent): Extension<AgentRow>, Json(mut req): Json<gateway::CheckRequest>) -> ApiResult<Json<Value>> {
    req.timeout_secs = Some(state.config.approval_wait(req.timeout_secs));
    let checked = gateway::check(&state.pool, agent.org_id, &agent, None, &req).await?.ok_or_else(|| bad("send {tool, action} or {tool_name, input}"))?;
    Ok(Json(checked.body))
}

async fn gateway_poll(State(state): State<AppState>, Extension(agent): Extension<AgentRow>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let a = crate::approvals::poll_detached(&state.pool, agent.org_id, Some(agent.id), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "approval not found".into()))?;
    Ok(Json(json!(a)))
}

#[derive(Deserialize)]
struct GatewayEvent {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    outcome: Option<String>,
    #[serde(default)]
    context: Option<Value>,
    #[serde(default)]
    metadata: Option<Value>,
}

async fn gateway_event(State(state): State<AppState>, Extension(agent): Extension<AgentRow>, Json(ev): Json<GatewayEvent>) -> ApiResult<StatusCode> {
    let (kind, default_outcome, status): (&'static str, &'static str, Option<&str>) = match ev.kind.as_str() {
        "task_started" => ("task_started", "started", Some("running")),
        "task_completed" => ("task_completed", "succeeded", Some("idle")),
        "execution_failure" => ("execution_failure", "failed", Some("idle")),
        "tool_call" => ("tool_call", "allowed", None),
        _ => return Err(bad("type must be task_started, task_completed, execution_failure or tool_call")),
    };
    let outcome: &'static str = match ev.outcome.as_deref() {
        None => default_outcome,
        Some("succeeded") => "succeeded",
        Some("failed") => "failed",
        Some("allowed") => "allowed",
        Some("denied") => "denied",
        Some("started") => "started",
        Some("stopped") => "stopped",
        Some(_) => return Err(bad("outcome must be started, succeeded, failed, stopped, allowed or denied")),
    };
    if agent.suspended() && kind == "task_started" {
        return Err(ApiError(StatusCode::FORBIDDEN, "this agent is suspended (agent suspended)".into()));
    }
    activity::record(
        &state.pool,
        agent.org_id,
        activity::NewEvent {
            agent_id: Some(agent.id),
            kind,
            tool: ev.tool.unwrap_or_else(|| "task".into()),
            action: ev.action.unwrap_or_default(),
            context: ev.context.unwrap_or(Value::Null),
            outcome,
            metadata: ev.metadata.unwrap_or(Value::Null),
            ..Default::default()
        },
    )
    .await?;
    agents::report_status(&state.pool, agent.id, status).await?;
    Ok(StatusCode::NO_CONTENT)
}
