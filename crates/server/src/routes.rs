//! HTTP surface. Developer routes take the developer key or a session cookie and
//! act in the caller's current org; worker routes take a static or per-org
//! worker token and act in that token's org. `/` serves the single-page UI.

use std::convert::Infallible;
use std::time::Duration;
use chrono::{DateTime, Utc};

use sidefleet_core::{
    Agent, Approval, ApprovalRequest, ArchiveRequest, ClaimRequest, PinRequest, SetReviewRequest, SnoozeRequest, StartReviewRequest, DecideApprovalRequest, CreateRunRequest, CreateRunResponse, FinishRunRequest, FollowUpRequest, ForkRequest,
    HeartbeatRequest, HeartbeatResponse, FileUpload, ImageUpload, LiveTextRequest, WorktreeCleanupRequest, WorktreeCleanupResult, PostEventsRequest, RegisterWorkerRequest, Run, RunControl, RunEvent,
    RunStatus, ISOLATION_MODES, LIVE_TEXT, LIVE_TEXT_MAX_BYTES, MAX_ATTACHED_FILES, MAX_ATTACHED_IMAGES, MAX_START_DELAY_DAYS, PERMISSION_MODES,
};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    middleware,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Extension, Json, Router,
};
use futures::Stream;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tower_http::{
    catch_panic::CatchPanicLayer,
    cors::CorsLayer,
    decompression::RequestDecompressionLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};
use uuid::Uuid;

use crate::approvals::{DecideOutcome, RequestOutcome};
use crate::auth::{self, Caller, Identity, WorkerAuth};
use crate::events::Update;
use crate::db::{self, AppendOutcome, FinishOutcome, FollowUpOutcome, ForkOutcome, PrOutcome, RestoreOutcome};
use crate::oauth::{self, public_base};
use crate::tenancy::{self, Decide, NewEnrollment, Poll, DEFAULT_ORG};
use crate::AppState;

/// The web app, built from `web/` with `pnpm build` and committed so a source
/// install needs only Rust. Embedded in release builds; read from disk in debug.
#[derive(rust_embed::Embed)]
#[folder = "web-dist/"]
struct WebApp;
const CONNECT_MD: &str = include_str!("../static/connect.md");
/// The longest a worker's claim is held waiting for a run (under common proxy idle timeouts).
const MAX_CLAIM_WAIT_SECS: u64 = 25;
/// How often a waiting claim looks again without being woken.
const CLAIM_RECHECK: Duration = Duration::from_secs(5);
/// Tasks and replies up to this many bytes; well under what an agent CLI accepts as an argument.
pub const MAX_TASK_BYTES: usize = 100_000;
/// One batch of worker events, images included.
pub const MAX_EVENTS_BODY_BYTES: usize = 64 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let dev = Router::new()
        // Tasks and replies can carry images (base64).
        .route("/v1/runs", post(create_run).get(list_runs).layer(DefaultBodyLimit::max(MAX_EVENTS_BODY_BYTES)))
        .route("/v1/runs/{id}", get(get_run))
        .route("/v1/runs/{id}/thread", get(get_thread))
        .route("/v1/runs/{id}/thread/events", get(get_thread_events))
        .route("/v1/runs/{id}/summary", get(run_summary))
        .route("/v1/runs/{id}/messages", post(follow_up).layer(DefaultBodyLimit::max(MAX_EVENTS_BODY_BYTES)))
        .route("/v1/runs/{id}/events", get(run_events_sse))
        .route("/v1/runs/{id}/stop", post(stop_run))
        .route("/v1/runs/{id}/start-now", post(start_now))
        .route("/v1/runs/{id}/restore", post(restore_run))
        .route("/v1/runs/{id}/fork", post(fork_run))
        .route("/v1/runs/{id}/pr", post(open_pr))
        .route("/v1/runs/{id}/pr/check", post(check_pr))
        .route("/v1/runs/{id}/pr/merge", post(merge_pr))
        .route("/v1/pull-requests", get(pull_requests))
        .route("/v1/pull-requests/refresh", post(refresh_pull_requests))
        .route("/v1/runs/{id}/archive", post(archive_run))
        .route("/v1/runs/{id}/snooze", post(snooze_run))
        .route("/v1/runs/{id}/pin", post(pin_run))
        .route("/v1/runs/{id}/review", axum::routing::put(set_run_review).post(start_run_review))
        .route("/v1/runs/{id}/approvals", get(list_approvals))
        .route("/v1/runs/{id}/approvals/{approval}/approve", post(approve_tool))
        .route("/v1/runs/{id}/approvals/{approval}/deny", post(deny_tool))
        .route("/v1/images/{id}", get(get_image))
        .route("/v1/files/{id}", get(get_file))
        .route("/v1/pages/{id}", get(get_page))
        .route("/v1/workers", get(list_workers))
        .route("/v1/workers/{id}", axum::routing::delete(delete_worker))
        .route("/v1/workers/{id}/update", post(request_update))
        .route("/v1/workers/{id}/commands", get(worker_commands))
        .route("/v1/workers/{id}/clean-worktrees", post(request_worktree_cleanup).get(worktree_cleanup_status))
        .route("/v1/repos", get(get_added_repos).put(put_added_repos))
        .route("/v1/setup", get(setup))
        // Chat agents (Hermes, OpenClaw, Claude) drive the fleet through MCP with an API token.
        .route("/mcp", get(crate::mcp::get).post(crate::mcp::post))
        .route("/v1/api-tokens", get(list_api_tokens).post(create_api_token))
        .route("/v1/api-tokens/{id}", axum::routing::delete(revoke_api_token))
        .route("/v1/api-tokens/{id}/updates", axum::routing::put(set_chat_updates).delete(clear_chat_updates))
        .route("/v1/api-tokens/{id}/updates/test", post(test_chat_updates))
        .route("/v1/orgs", post(create_org))
        .route("/v1/orgs/{org}", axum::routing::patch(rename_org))
        .route("/v1/orgs/{org}/tokens", get(list_tokens).post(create_token))
        .route("/v1/orgs/{org}/tokens/{id}", axum::routing::delete(revoke_token))
        .route("/v1/orgs/{org}/members", get(list_members).post(add_member))
        .route("/v1/enrollments", get(list_enrollments))
        .route("/v1/enrollments/lookup", post(lookup_enrollment))
        .route("/v1/enrollments/{id}/approve", post(approve_enrollment))
        .route("/v1/enrollments/{id}/deny", post(deny_enrollment))
        .route("/v1/runs/{id}/integrate", post(integrate_run))
        .route("/v1/rooms/{id}/tasks", post(create_room_task).layer(DefaultBodyLimit::max(MAX_EVENTS_BODY_BYTES)))
        .merge(crate::inbox::router())
        .merge(crate::team::router())
        .merge(crate::rooms::router())
        .merge(crate::machines::router())
        .merge(crate::prefs::router())
        .merge(crate::projects::router())
        .merge(crate::review_actions::router())
        .merge(crate::new_repos::router())
        .merge(crate::control::router())
        .merge(crate::signins::router())
        .merge(crate::titles::router())
        .merge(crate::usage::router())
        .merge(crate::benchmarks::router())
        .merge(crate::budgets::router())
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_dev));

    let worker = Router::new()
        .route("/v1/worker/register", post(register_worker))
        .route("/v1/worker/heartbeat", post(heartbeat))
        .route("/v1/worker/update-ack", post(update_ack))
        .route("/v1/worker/worktree-cleanup", post(worktree_cleanup_done))
        .route("/v1/worker/claim", post(claim_run))
        .merge(crate::new_repos::worker_router())
        .merge(crate::signins::worker_router())
        .merge(crate::titles::worker_router())
        .merge(crate::budgets::worker_router())
        // Events can carry screenshots (base64), well past axum's 2 MB default.
        .route("/v1/worker/runs/{id}/events", post(post_events).layer(DefaultBodyLimit::max(MAX_EVENTS_BODY_BYTES)))
        .route("/v1/worker/runs/{id}/live", post(post_live_text))
        .route("/v1/worker/runs/{id}/control", get(run_control))
        .route("/v1/worker/runs/{id}/approvals", post(request_approval))
        .route("/v1/worker/runs/{id}/approvals/{approval}", get(poll_approval))
        .route("/v1/worker/runs/{id}/policy", post(check_policy))
        .route("/v1/worker/images/{id}", get(worker_get_image))
        .route("/v1/worker/files/{id}", get(worker_get_file))
        .route("/v1/worker/runs/{id}/finish", post(finish_run))
        .route("/v1/worker/prs", post(report_prs))
        .route("/v1/worker/pull-requests", post(report_authored_prs))
        // Workers gzip what they post (see HeartbeatResponse::accepts_gzip): smaller, and a
        // firewall in front of the server can't mistake agent output for an attack. Inside the
        // token check, and the body limits above count the decompressed bytes.
        .route_layer(RequestDecompressionLayer::new().gzip(true).no_br().no_deflate().no_zstd())
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_worker));

    Router::new()
        .route("/", get(index))
        .route("/_app/{*path}", get(web_asset))
        .route("/robots.txt", get(|| web_file("robots.txt")))
        .route("/favicon.ico", get(|| web_file("favicon.ico")))
        .route("/apple-touch-icon.png", get(|| web_file("apple-touch-icon.png")))
        .route("/icon-192.png", get(|| web_file("icon-192.png")))
        .route("/icon-512.png", get(|| web_file("icon-512.png")))
        .route("/maskable-512.png", get(|| web_file("maskable-512.png")))
        .route("/manifest.webmanifest", get(|| web_file("manifest.webmanifest")))
        .route("/service-worker.js", get(|| web_file("service-worker.js")))
        .route("/healthz", get(healthz))
        .route("/connect.md", get(connect_md))
        .route("/auth/github/login", get(oauth::login))
        .route("/auth/github/callback", get(oauth::callback))
        .route("/auth/logout", post(oauth::logout))
        .route("/v1/auth", get(auth_methods))
        .route("/v1/me", get(me))
        .route("/v1/enroll", post(enroll))
        .route("/v1/enroll/{id}", get(enroll_poll))
        .merge(crate::team::public_router())
        .merge(crate::signin::router())
        .merge(dev)
        .merge(worker)
        .merge(crate::control::gateway_router(state.clone()))
        .layer(CorsLayer::permissive())
        // gzip/brotli for the page, assets and JSON; the default predicate skips SSE.
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(CatchPanicLayer::custom(crate::request_log::panic_response))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(crate::request_log::RequestSpan)
                .on_request(())
                .on_response(crate::request_log::LogResponse)
                .on_failure(crate::request_log::LogFailure),
        )
        // Outermost: give every request an id (kept if the client sent one) and echo it back.
        .layer(PropagateRequestIdLayer::new(crate::request_log::REQUEST_ID))
        .layer(SetRequestIdLayer::new(crate::request_log::REQUEST_ID, MakeRequestUuid))
        .with_state(state)
}

async fn index() -> Response {
    web_file("index.html").await
}

async fn web_asset(Path(path): Path<String>) -> Response {
    web_file(&format!("_app/{path}")).await
}

async fn web_file(path: &str) -> Response {
    let Some(file) = WebApp::get(path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    // Hashed build output never changes; the page itself must always be fresh.
    let cache = if path.starts_with("_app/immutable/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    (
        [
            (axum::http::header::CONTENT_TYPE, file.metadata.mimetype().to_string()),
            (axum::http::header::CACHE_CONTROL, cache.to_string()),
        ],
        file.data,
    )
        .into_response()
}

/// Instructions an agent on another machine can read to set itself up as a
/// worker. Contains no secrets, so it is public; the token travels in the
/// prompt the user pastes, never in this document.
async fn connect_md(State(state): State<AppState>, headers: HeaderMap) -> ([(axum::http::HeaderName, &'static str); 1], String) {
    (
        [(axum::http::header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
        CONNECT_MD.replace("{{ORIGIN}}", &public_base(&state, &headers)),
    )
}

/// Liveness plus a database round trip, for the platform's health check.
async fn healthz(State(state): State<AppState>) -> Response {
    match tokio::time::timeout(Duration::from_secs(3), sqlx::query("SELECT 1").execute(&state.pool)).await {
        Ok(Ok(_)) => "ok".into_response(),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "database unavailable").into_response(),
    }
}

// ---- errors ----

pub(crate) struct ApiError(pub(crate) StatusCode, pub(crate) String);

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

pub(crate) fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "run not found".into())
}

fn forbidden(msg: &str) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, msg.into())
}

/// 402: the org's plan does not allow this.
fn over_limit(caller_plan: &str, what: String) -> ApiError {
    ApiError(StatusCode::PAYMENT_REQUIRED, format!("{what} on the {caller_plan} plan. Upgrade the org's plan or free one up."))
}

/// Refuse a new run when the org already has as many in flight as its plan allows.
pub(crate) async fn check_run_limit(state: &AppState, caller: &Caller) -> Result<(), ApiError> {
    if let Some(l) = caller.org.limits {
        if db::count_active_runs(&state.pool, caller.org_id()).await? >= l.parallel_runs {
            return Err(over_limit(&caller.org.plan, format!("{} can be queued or running at once", sidefleet_core::plural(l.parallel_runs as u64, "run"))));
        }
    }
    Ok(())
}

// ---- developer API ----

async fn create_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(req): Json<CreateRunRequest>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    start_run(&state, &caller, req, None).await
}

/// Start a task in a room: the room's repo, a room brief for the agent, and the
/// room branch to start from once something has been merged into it.
async fn create_room_task(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(mut req): Json<serde_json::Value>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let room = crate::rooms::get(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "room not found".into()))?;
    if room.archived_at.is_some() {
        return Err(ApiError(StatusCode::CONFLICT, "this room is archived; bring it back to start tasks in it".into()));
    }
    let Some(obj) = req.as_object_mut() else {
        return Err(ApiError(StatusCode::BAD_REQUEST, "expected a JSON object".into()));
    };
    obj.insert("repo".into(), json!(room.repo));
    let req: CreateRunRequest = serde_json::from_value(req).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("invalid body: {e}")))?;
    start_run(&state, &caller, req, Some(room)).await
}

async fn start_run(
    state: &AppState,
    caller: &Caller,
    req: CreateRunRequest,
    room: Option<crate::rooms::Room>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let task = req.task.trim();
    if task.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "task must not be empty".into()));
    }
    if task.len() > MAX_TASK_BYTES {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("task is too long ({} characters; the limit is {})", task.chars().count(), MAX_TASK_BYTES)));
    }
    let agent = parse_agent(req.agent.as_deref())?;
    let model = req.model.trim();
    agent.check_model(model).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    let effort = check_effort(agent, req.effort.as_deref())?;
    let repo = req.repo.trim();
    if repo.is_empty() || repo.contains("..") || repo.starts_with('/') {
        return Err(ApiError(StatusCode::BAD_REQUEST, "repo must be a relative repo name".into()));
    }
    check_images(&req.images)?;
    check_files(&req.files)?;
    let mode = check_permission_mode(req.permission_mode.as_deref())?;
    check_full_access(caller, mode)?;
    check_ask_agent(mode, agent)?;
    let isolation = match req.isolation.as_deref() {
        None | Some("") => "worktree",
        Some(i) if ISOLATION_MODES.contains(&i) => i,
        Some(_) => return Err(ApiError(StatusCode::BAD_REQUEST, format!("isolation must be one of {}", ISOLATION_MODES.join(", ")))),
    };
    let start_at = check_start_at(req.start_at)?;
    if room.is_some() && start_at.is_some() {
        // Its brief says what teammates are doing now, which would be stale by then.
        return Err(ApiError(StatusCode::BAD_REQUEST, "a room's tasks start right away; start_at is for tasks outside rooms".into()));
    }
    let worker = own_machine(state, caller, req.worker_id.as_deref()).await?;
    if room.is_some() && isolation != "worktree" {
        return Err(ApiError(StatusCode::BAD_REQUEST, "a room's tasks work in their own worktree, so they can be merged into the room branch".into()));
    }
    let review = match req.review.as_ref() {
        Some(v) => crate::review::parse_setting(v)
            .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?
            .to_stored(),
        None => crate::review::project_setting(&state.pool, caller.org_id(), repo).await?.0,
    };
    let (brief, from_branch) = match &room {
        Some(r) => (Some(crate::rooms::brief_for(&state.pool, r, None, true).await?), r.integrated_at.map(|_| r.branch.clone())),
        None => (None, None),
    };
    let new = db::NewRun {
        task,
        agent,
        model,
        effort,
        repo,
        permission_mode: mode,
        isolation,
        pinned_worker_id: worker,
        failover: req.failover,
        images: &req.images,
        files: &req.files,
        created_by: caller.user_id(),
        room_id: room.as_ref().map(|r| r.id),
        context: brief.as_deref(),
        resume_from_branch: from_branch.as_deref(),
        start_at,
        review,
    };
    check_run_limit(state, caller).await?;
    let (run, ev) = db::create_run(&state.pool, caller.org_id(), new).await?;
    tag_run(state, caller, run.id).await?;
    state.events.publish(ev);
    tracing::info!(run_id = %run.id, agent = %run.agent, model = %run.model, repo = %run.repo, start_at = ?run.start_at, "run queued");
    Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
}

/// A start time for a new task: in the future and at most `MAX_START_DELAY_DAYS`
/// ahead. One already past (a slow phone, a clock a little off) means now.
fn check_start_at(at: Option<DateTime<Utc>>) -> Result<Option<DateTime<Utc>>, ApiError> {
    let Some(at) = at else { return Ok(None) };
    let now = Utc::now();
    if at <= now {
        return Ok(None);
    }
    if at > now + chrono::Duration::days(MAX_START_DELAY_DAYS) {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("start_at can be at most {MAX_START_DELAY_DAYS} days ahead")));
    }
    Ok(Some(at))
}

fn parse_agent(agent: Option<&str>) -> Result<Agent, ApiError> {
    match agent.map(str::trim) {
        None | Some("") => Ok(Agent::Claude),
        Some(a) => Agent::parse(a).ok_or_else(|| {
            let all: Vec<&str> = sidefleet_core::AGENTS.iter().map(Agent::as_str).collect();
            ApiError(StatusCode::BAD_REQUEST, format!("agent must be one of {}", all.join(", ")))
        }),
    }
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    /// List archived threads instead of the others.
    #[serde(default)]
    archived: bool,
}
fn default_limit() -> i64 {
    50
}

async fn list_runs(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<ListQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    Ok(json_unless_same(&headers, &db::list_runs(&state.pool, caller.org_id(), q.limit.clamp(1, 500), q.archived).await?))
}

/// `body` as JSON, or an empty `304` when the caller already has exactly this. For a large
/// answer that is polled and rarely changes: every open page asks for the run list every few
/// seconds. Browsers keep the last answer and send its `ETag` back by themselves; `no-cache`
/// makes them ask every time.
fn json_unless_same<T: serde::Serialize>(headers: &HeaderMap, body: &T) -> Response {
    let json = match serde_json::to_string(body) {
        Ok(json) => json,
        Err(e) => return crate::request_log::error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let hash = auth::sha256_hex(&json);
    // Weak, because compression changes the bytes sent but not what they say.
    let etag = format!("W/\"{hash}\"");
    let same = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|tag| tag.trim().trim_start_matches("W/").trim_matches('"') == hash);
    let caching = [
        (header::ETAG, etag),
        (header::CACHE_CONTROL, "private, no-cache".to_owned()),
        // The same address answers differently per user and per org.
        (header::VARY, "authorization, cookie, x-sidefleet-org".to_owned()),
    ];
    if same {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    (caching, [(header::CONTENT_TYPE, "application/json")], json).into_response()
}

/// Attached images must be raster images the agents can read, and not too many or too large.
fn check_images(images: &[ImageUpload]) -> Result<(), ApiError> {
    use base64::Engine;
    let bad = |m: String| Err(ApiError(StatusCode::BAD_REQUEST, m));
    if images.len() > MAX_ATTACHED_IMAGES {
        return bad(format!("at most {MAX_ATTACHED_IMAGES} images per message"));
    }
    for img in images {
        if !db::IMAGE_TYPES.contains(&img.media_type.as_str()) {
            return bad(format!("images must be PNG, JPEG, GIF or WebP, not {}", img.media_type));
        }
        match base64::engine::general_purpose::STANDARD.decode(&img.data) {
            Ok(b) if b.len() > db::MAX_IMAGE_BYTES => return bad(format!("an image is over {} MB", db::MAX_IMAGE_BYTES / 1024 / 1024)),
            Ok(_) => {}
            Err(_) => return bad("an image is not valid base64".into()),
        }
    }
    Ok(())
}

/// An effort the agent takes, or None (absent or empty) for its default.
fn check_effort(agent: Agent, effort: Option<&str>) -> Result<Option<&str>, ApiError> {
    match effort.map(str::trim) {
        None | Some("") => Ok(None),
        Some(e) => agent.check_effort(e).map(|_| Some(e)).map_err(|m| ApiError(StatusCode::BAD_REQUEST, m)),
    }
}

fn check_permission_mode(mode: Option<&str>) -> Result<Option<&str>, ApiError> {
    match mode {
        None | Some("") => Ok(None),
        Some(m) if PERMISSION_MODES.contains(&m) => Ok(Some(m)),
        Some(_) => Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("permission_mode must be one of {}", PERMISSION_MODES.join(", ")),
        )),
    }
}

/// A message sent through an API token: its chat app hears how the task goes.
pub(crate) async fn tag_run(state: &AppState, caller: &Caller, run: Uuid) -> Result<(), ApiError> {
    if let Some(t) = caller.token {
        tenancy::tag_run(&state.pool, run, t).await?;
    }
    Ok(())
}

/// A machine chosen for a run: it must exist and be the caller's own (machines run only their owner's tasks).
async fn own_machine<'a>(state: &AppState, caller: &Caller, worker: Option<&'a str>) -> Result<Option<&'a str>, ApiError> {
    let Some(w) = worker.map(str::trim).filter(|w| !w.is_empty()) else { return Ok(None) };
    if !db::worker_exists(&state.pool, caller.org_id(), w).await? {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("no machine is registered as {w}")));
    }
    if db::worker_owner(&state.pool, caller.org_id(), w).await? != caller.user_id() {
        return Err(forbidden(&format!("{w} is a teammate's machine; tasks only run on their owner's machines")));
    }
    Ok(Some(w))
}

/// The thread `id` belongs to, if the caller may make its agent do things: only its creator
/// may (their machine runs it). Anyone can still read and fork it.
pub(crate) async fn own_thread(state: &AppState, caller: &Caller, id: Uuid) -> Result<Run, ApiError> {
    let run = db::get_run(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    let root = match run.parent_id {
        Some(p) => db::get_run(&state.pool, caller.org_id(), p).await?.ok_or_else(not_found)?,
        None => run,
    };
    match root.created_by {
        Some(owner) if Some(owner) != caller.user_id() => {
            let login: Option<String> = sqlx::query_scalar("SELECT login FROM users WHERE id = $1").bind(owner).fetch_optional(&state.pool).await?;
            let who = login.map_or_else(|| "a teammate".to_string(), |l| format!("@{l}"));
            Err(forbidden(&format!("this is {who}'s task and it runs on their machine; fork it to continue on yours")))
        }
        _ => Ok(root),
    }
}

/// Full access runs any command without asking, so an API token needs the `full` scope to
/// start a run with it, or to continue (reply to, fork) a thread that runs with it.
pub(crate) fn check_full_access(caller: &Caller, mode: Option<&str>) -> Result<(), ApiError> {
    if mode == Some(FULL_ACCESS_MODE) && !caller.is_full() {
        return Err(forbidden("full access (bypassPermissions) needs an API token with the full scope; choose another permission_mode"));
    }
    Ok(())
}
const FULL_ACCESS_MODE: &str = "bypassPermissions";

/// "Ask me" relays Claude Code's permission prompts; the other agents have no such hook yet.
fn check_ask_agent(mode: Option<&str>, agent: Agent) -> Result<(), ApiError> {
    if mode == Some(sidefleet_core::ASK_MODE) && agent != Agent::Claude {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("\"Ask me\" works with Claude Code only for now, not {}", agent.display_name())));
    }
    Ok(())
}

/// The thread in a few lines, for scripts and chat agents (see `summary`).
async fn run_summary(State(state): State<AppState>, Extension(caller): Extension<Caller>, headers: HeaderMap, Path(id): Path<Uuid>) -> Result<Json<serde_json::Value>, ApiError> {
    let base = public_base(&state, &headers);
    Ok(Json(crate::summary::thread(&state.pool, caller.org_id(), id, &base).await?.ok_or_else(not_found)?))
}

/// All runs of the thread this run belongs to, root first.
async fn get_thread(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Run>>, ApiError> {
    let run = db::get_run(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    Ok(Json(db::thread_runs(&state.pool, caller.org_id(), run.parent_id.unwrap_or(run.id)).await?))
}

/// All stored events for every run in the thread this run belongs to, oldest run first and in sequence order.
async fn get_thread_events(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<RunEvent>>, ApiError> {
    let run = db::get_run(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    Ok(Json(db::thread_events(&state.pool, caller.org_id(), run.parent_id.unwrap_or(run.id)).await?))
}

/// Continue the conversation: queue a run that resumes the thread's session, with the same agent
/// or, when `agent` names another, with that one (it gets a transcript of the thread so far).
/// While an earlier message runs, the new one waits behind it (stop that one to send this now).
async fn follow_up(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<FollowUpRequest>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let task = req.task.trim();
    if task.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "message must not be empty".into()));
    }
    if task.len() > MAX_TASK_BYTES {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("message is too long ({} characters; the limit is {})", task.chars().count(), MAX_TASK_BYTES)));
    }
    let agent = match req.agent.as_deref().map(str::trim) {
        None | Some("") => None,
        a => Some(parse_agent(a)?),
    };
    check_images(&req.images)?;
    check_files(&req.files)?;
    let mode = check_permission_mode(req.permission_mode.as_deref())?;
    if let Some(a) = agent {
        check_ask_agent(mode, a)?;
    }
    let root = own_thread(&state, &caller, id).await?;
    let Some(run) = db::get_run(&state.pool, caller.org_id(), id).await? else {
        return Err(not_found());
    };
    // A room's task hears what its teammates did since.
    let update = match root.room_id {
        Some(r) => match crate::rooms::get(&state.pool, caller.org_id(), r).await? {
            Some(room) => Some(crate::rooms::brief_for(&state.pool, &room, Some(root.id), false).await?),
            None => None,
        },
        None => None,
    };
    // Without a mode the reply keeps the thread's latest work run's mode (not a review's).
    let inherited = match mode {
        Some(_) => None,
        None => {
            let thread = db::thread_runs(&state.pool, caller.org_id(), run.parent_id.unwrap_or(run.id)).await?;
            thread
                .iter()
                .rev()
                .find(|r| r.kind == "agent" && r.review_of.is_none())
                .or_else(|| thread.last())
                .and_then(|r| r.permission_mode.clone())
        }
    };
    check_full_access(&caller, mode.or(inherited.as_deref()))?;
    check_run_limit(&state, &caller).await?;
    match db::create_follow_up(
        &state.pool,
        caller.org_id(),
        id,
        task,
        agent,
        req.model.as_deref().map(str::trim),
        req.effort.as_deref().map(str::trim),
        mode,
        &req.images,
        &req.files,
        caller.user_id(),
        update.as_deref(),
        None,
    )
    .await?
    {
        FollowUpOutcome::Created(run, ev) => {
            tag_run(&state, &caller, run.id).await?;
            state.events.publish(ev);
            tracing::info!(run_id = %run.id, parent = ?run.parent_id, "follow-up queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        FollowUpOutcome::NotFound => Err(not_found()),
        FollowUpOutcome::QueueFull => Err(ApiError(StatusCode::CONFLICT, format!("{} messages are already waiting; wait for them or stop some", db::MAX_QUEUED_MESSAGES))),
        FollowUpOutcome::BadModel(e) => Err(ApiError(StatusCode::BAD_REQUEST, e)),
        FollowUpOutcome::AgentMissing(w) => Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("{w} doesn't have {}; the thread's files are there, so pick an agent installed on it", agent.map_or("that agent", |a| a.as_str())),
        )),
    }
}

/// Put the thread's files back to how they were before this run started.
async fn restore_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    own_thread(&state, &caller, id).await?;
    check_run_limit(&state, &caller).await?;
    match db::create_restore(&state.pool, caller.org_id(), id, caller.user_id()).await? {
        RestoreOutcome::Created(run, ev) => {
            state.events.publish(ev);
            tracing::info!(run_id = %run.id, restores = %id, "restore queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        RestoreOutcome::NotFound => Err(not_found()),
        RestoreOutcome::Busy(_) => Err(ApiError(StatusCode::CONFLICT, "the thread is still running; wait for it to finish or stop it".into())),
        RestoreOutcome::InPlace => Err(ApiError(StatusCode::CONFLICT, "this task ran in the checkout itself; only tasks in their own worktree can be restored".into())),
        RestoreOutcome::NoCheckpoint => Err(ApiError(StatusCode::CONFLICT, "this message has no snapshot to restore".into())),
    }
}

/// Push the thread's branch and open a pull request for it (or update the open one).
/// The body, all optional: `{title, body, write, draft, exclude}`.
async fn open_pr(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let opts: db::PrOptions = if body.iter().all(u8::is_ascii_whitespace) {
        Default::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("bad pull request options: {e}")))?
    };
    let too_long = |s: &Option<String>, n: usize| s.as_ref().is_some_and(|s| s.chars().count() > n);
    if too_long(&opts.title, 300) || too_long(&opts.body, 20_000) || opts.exclude.len() > 1000 || opts.exclude.iter().any(|p| p.is_empty() || p.len() > 1024 || p.contains('\0')) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad pull request options: the title, description or file list is too long".into()));
    }
    own_thread(&state, &caller, id).await?;
    check_run_limit(&state, &caller).await?;
    match db::create_pr_run(&state.pool, caller.org_id(), id, caller.user_id(), &opts).await? {
        PrOutcome::Created(run, ev) => {
            tag_run(&state, &caller, run.id).await?;
            state.events.publish(ev);
            tracing::info!(run_id = %run.id, thread = %id, "pull request queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        other => Err(branch_run_error(other, "open a pull request from")),
    }
}

/// Merge the thread's open pull request on GitHub, from its machine. `{method}`: `squash`, `merge` or `rebase`.
async fn merge_pr(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<MergeBody>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    if !matches!(req.method.as_str(), "squash" | "merge" | "rebase") {
        return Err(ApiError(StatusCode::BAD_REQUEST, "method is squash, merge or rebase".into()));
    }
    own_thread(&state, &caller, id).await?;
    check_run_limit(&state, &caller).await?;
    match db::create_merge_run(&state.pool, caller.org_id(), id, caller.user_id(), &req.method).await? {
        PrOutcome::Created(run, ev) => {
            tag_run(&state, &caller, run.id).await?;
            state.events.publish(ev);
            tracing::info!(run_id = %run.id, thread = %id, method = %req.method, "merge queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        other => Err(branch_run_error(other, "merge")),
    }
}

#[derive(Deserialize)]
struct MergeBody {
    method: String,
}

/// Why a run on a thread's branch wasn't queued. `what` finishes "no branch of its own to …".
fn branch_run_error(outcome: PrOutcome, what: &str) -> ApiError {
    match outcome {
        PrOutcome::Created(..) | PrOutcome::NotFound => not_found(),
        PrOutcome::Busy(_) => ApiError(StatusCode::CONFLICT, "the thread is still running; wait for it to finish or stop it".into()),
        PrOutcome::InPlace => ApiError(StatusCode::CONFLICT, format!("this task ran in the checkout itself, so it has no branch of its own to {what}")),
        PrOutcome::NoMachine => ApiError(StatusCode::CONFLICT, "no machine has run this task yet".into()),
        PrOutcome::TooOld(why) => ApiError(StatusCode::CONFLICT, why),
        PrOutcome::NoOpenPr => ApiError(StatusCode::CONFLICT, "this thread has no open pull request".into()),
    }
}

/// The Pull requests page: what your machines found on GitHub, and how recently.
async fn pull_requests(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(db::pull_requests(&state.pool, caller.org_id(), caller.user_id()).await?))
}

/// Ask your machines to look on GitHub again; they do on their next heartbeat.
async fn refresh_pull_requests(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<StatusCode, ApiError> {
    db::want_prs(&state.pool, caller.org_id(), caller.user_id()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Ask the machine that opened the thread's pull request to look at it again on its next
/// heartbeat, rather than when it's next due. Asking again within half a minute does nothing.
async fn check_pr(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let root = own_thread(&state, &caller, id).await?;
    if !db::check_pr_soon(&state.pool, caller.org_id(), root.id).await? {
        return Err(ApiError(StatusCode::CONFLICT, "this thread has no open pull request to check".into()));
    }
    Ok(StatusCode::ACCEPTED)
}

/// Merge a room task's branch into the room's branch, on the machine with its worktree.
async fn integrate_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let root = own_thread(&state, &caller, id).await?;
    let room = match root.room_id {
        Some(r) => crate::rooms::get(&state.pool, caller.org_id(), r).await?,
        None => None,
    };
    let Some(room) = room else {
        return Err(ApiError(StatusCode::CONFLICT, "this task isn't in a room".into()));
    };
    check_run_limit(&state, &caller).await?;
    match db::create_integrate_run(&state.pool, caller.org_id(), id, caller.user_id(), &room.branch).await? {
        PrOutcome::Created(run, ev) => {
            state.events.publish(ev);
            tracing::info!(run_id = %run.id, thread = %root.id, room = %room.id, "integration queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        PrOutcome::NotFound => Err(not_found()),
        PrOutcome::Busy(_) => Err(ApiError(StatusCode::CONFLICT, "the task is still running; wait for it to finish or stop it".into())),
        PrOutcome::InPlace => Err(ApiError(StatusCode::CONFLICT, "this task ran in the checkout itself, so it has no branch to merge".into())),
        PrOutcome::NoMachine => Err(ApiError(StatusCode::CONFLICT, "no machine has run this task yet".into())),
        other => Err(branch_run_error(other, "merge")),
    }
}

/// Fork the thread at this message into a new thread, with any agent and model.
async fn fork_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<ForkRequest>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let task = req.task.trim();
    if task.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "message must not be empty".into()));
    }
    if task.len() > MAX_TASK_BYTES {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("message is too long ({} characters; the limit is {})", task.chars().count(), MAX_TASK_BYTES)));
    }
    let agent = parse_agent(req.agent.as_deref())?;
    let model = req.model.trim();
    agent.check_model(model).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    let effort = check_effort(agent, req.effort.as_deref())?;
    let mode = check_permission_mode(req.permission_mode.as_deref())?;
    check_ask_agent(mode, agent)?;
    let context_budget = crate::fork::budget(task);
    let worker = own_machine(&state, &caller, req.worker_id.as_deref()).await?;
    let Some(target) = db::get_run(&state.pool, caller.org_id(), id).await? else {
        return Err(not_found());
    };
    // Without a mode the fork keeps the message's.
    check_full_access(&caller, mode.or(target.permission_mode.as_deref()))?;
    let review = crate::review::project_setting(&state.pool, caller.org_id(), &target.repo).await?.0;
    let new = db::NewFork { task, agent, model, effort, permission_mode: mode, worker_id: worker, context_budget, created_by: caller.user_id(), review };
    check_run_limit(&state, &caller).await?;
    match db::create_fork(&state.pool, caller.org_id(), id, new).await? {
        ForkOutcome::Created(run, ev, handoff) => {
            tag_run(&state, &caller, run.id).await?;
            state.events.publish(ev);
            if let Some(h) = handoff {
                tracing::info!(run_id = %h.run_id, fork = %run.id, "handoff queued");
                state.events.publish(h);
            }
            tracing::info!(run_id = %run.id, forked_from = %id, agent = %run.agent, model = %run.model, "fork queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        ForkOutcome::NotFound => Err(not_found()),
        ForkOutcome::NotFinished(_) => Err(ApiError(StatusCode::CONFLICT, "this message is still running; fork it once it finishes".into())),
        ForkOutcome::AgentMissing(w) => Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("{w} doesn't have {}; pick an agent installed there, or another machine", agent.as_str()),
        )),
    }
}

async fn get_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Run>, ApiError> {
    db::get_run(&state.pool, caller.org_id(), id).await?.map(Json).ok_or_else(not_found)
}

/// Attached files: any type (the agent reads them), but not too many or too large.
fn check_files(files: &[FileUpload]) -> Result<(), ApiError> {
    use base64::Engine;
    let bad = |m: String| Err(ApiError(StatusCode::BAD_REQUEST, m));
    if files.len() > MAX_ATTACHED_FILES {
        return bad(format!("at most {MAX_ATTACHED_FILES} files per message"));
    }
    for f in files {
        match base64::engine::general_purpose::STANDARD.decode(&f.data) {
            Ok(b) if b.len() > db::MAX_FILE_BYTES => return bad(format!("{} is over {} MB", db::clean_file_name(&f.name), db::MAX_FILE_BYTES / 1024 / 1024)),
            Ok(_) => {}
            Err(_) => return bad(format!("{} is not valid base64", db::clean_file_name(&f.name))),
        }
    }
    Ok(())
}

/// An attached file, for the page. Always a download, never shown inline: a
/// file of any type served from this origin (HTML, SVG) could otherwise run script.
async fn get_file(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    file_response(&state, caller.org_id(), id).await
}

/// An attached file, for the worker that runs its message.
async fn worker_get_file(State(state): State<AppState>, Extension(auth): Extension<WorkerAuth>, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    for org in &auth.orgs {
        if db::get_file(&state.pool, *org, id).await?.is_some() {
            return file_response(&state, *org, id).await;
        }
    }
    Err(ApiError(StatusCode::NOT_FOUND, "file not found".into()))
}

async fn file_response(state: &AppState, org: Uuid, id: Uuid) -> Result<Response, ApiError> {
    let (name, data) = db::get_file(&state.pool, org, id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "file not found".into()))?;
    // ASCII fallback plus the UTF-8 name (RFC 6266).
    let ascii: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._- ".contains(c) { c } else { '_' }).collect();
    let utf8: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"._-".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{utf8}")),
            (axum::http::header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_string()),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

/// The policy a page's text is served under: were it ever opened as a document, it
/// would run nothing and reach nothing.
pub const PAGE_CSP: &str = "default-src 'none'; sandbox";

/// An HTML page an agent showed (`show_html`), as plain text: the page fetches it with
/// its key and puts it in a sandboxed frame. Never served as HTML from this origin.
async fn get_page(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    let html = db::get_page(&state.pool, caller.org_id(), id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "page not found".into()))?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string()),
            (axum::http::header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_string()),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (axum::http::header::CONTENT_SECURITY_POLICY, PAGE_CSP.to_string()),
        ],
        html,
    )
        .into_response())
}

/// An image from a tool result. Fetched by the page with its key, never embedded by URL.
async fn get_image(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    image_response(&state, caller.org_id(), id).await
}

/// An image attached to a message, for the worker that runs it.
async fn worker_get_image(State(state): State<AppState>, Extension(auth): Extension<WorkerAuth>, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    // An image of a run in any org the machine serves.
    for org in &auth.orgs {
        if db::get_image(&state.pool, *org, id).await?.is_some() {
            return image_response(&state, *org, id).await;
        }
    }
    Err(ApiError(StatusCode::NOT_FOUND, "image not found".into()))
}

/// An image of `org`'s runs; other orgs' images read as missing.
async fn image_response(state: &AppState, org: Uuid, id: Uuid) -> Result<Response, ApiError> {
    let (media_type, data) = db::get_image(&state.pool, org, id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "image not found".into()))?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, media_type),
            (axum::http::header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_string()),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

async fn stop_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Run>, ApiError> {
    // Stopping is always safe, so an org owner may stop anyone's.
    if !caller.is_owner() {
        own_thread(&state, &caller, id).await?;
    }
    let (run, ev) = db::request_stop(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    let had_ev = ev.is_some();
    if let Some(ev) = ev {
        state.events.publish(ev);
    }
    if had_ev && run.review_of.is_some() && run.status == RunStatus::Stopped {
        crate::chat_updates::run_finished(&state, caller.org_id(), &run);
    }
    tracing::info!(run_id = %id, status = run.status.as_str(), "stop requested");
    Ok(Json(run))
}

/// Start a task scheduled for later right away.
async fn start_now(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<Json<Run>, ApiError> {
    own_thread(&state, &caller, id).await?;
    let (run, ev) = db::start_now(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    if let Some(ev) = ev {
        state.events.publish(ev);
        tracing::info!(run_id = %id, "scheduled run started early");
    }
    Ok(Json(run))
}

/// What the page needs to show a copy-paste "connect a machine" command. In
/// the default org it hands out the first static worker token; other orgs
/// connect machines by approving them on the page or with a token they create.
async fn setup(State(state): State<AppState>, Extension(caller): Extension<Caller>, headers: HeaderMap) -> Json<serde_json::Value> {
    let default = caller.org_id() == DEFAULT_ORG;
    let static_tokens = if default { state.config.worker_tokens.as_slice() } else { &[] };
    Json(json!({
        "control_url": public_base(&state, &headers),
        "worker_token": static_tokens.first().cloned().unwrap_or_default(),
        "worker_token_count": static_tokens.len(),
        "version": env!("CARGO_PKG_VERSION"),
        "build": state.config.build,
        "host_worker": if default { state.config.host_worker.clone() } else { None },
        "hosted": state.config.hosted(),
    }))
}

async fn list_workers(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<serde_json::Value>, ApiError> {
    let org = caller.org_id();
    let workers = db::list_workers(&state.pool, org).await?;
    let mut limits = db::active_limits(&state.pool, org).await?;
    let mut out = Vec::with_capacity(workers.len());
    let owners = db::worker_owners(&state.pool, org).await?;
    let guests = db::guest_workers(&state.pool, org).await?;
    for w in workers {
        let online = db::is_online(w.last_heartbeat_at);
        let mut v = serde_json::to_value(&w).unwrap_or(json!({}));
        v["online"] = json!(online);
        let owner = owners.get(&w.id).cloned().flatten();
        let owner_id = owner.as_ref().map(|(id, _)| *id);
        v["mine"] = json!(owner_id == caller.user_id());
        // Which repos a teammate's machine has checked out is their business; it only runs their tasks.
        if owner_id.is_some() && owner_id != caller.user_id() {
            v["capabilities"]["repos"] = json!([]);
        }
        // Slash commands are many and long, and this list is polled: the composer asks
        // for one machine's with /v1/workers/{id}/commands when someone types `/`.
        if let Some(c) = v["capabilities"]["agents"]["claude"].as_object_mut() {
            c.remove("commands");
        }
        if let Some(repos) = v["capabilities"]["repos"].as_array_mut() {
            for r in repos.iter_mut().filter_map(|r| r.as_object_mut()) {
                r.remove("commands");
            }
        }
        v["owner"] = owner.map_or(json!(null), |(id, login)| json!({ "id": id, "login": login }));
        // Agents whose usage limit this machine hit: agent -> when it resets.
        v["limited_until"] = json!(limits.remove(&w.id).unwrap_or_default());
        // Connected to another org of its owner's; doesn't count against this org's plan.
        v["guest"] = json!(guests.contains(&w.id));
        v["update_requested"] = json!(db::update_requested(&state.pool, &[org], &w.id).await?);
        let (pending, _, cleanup) = db::worktree_cleanup(&state.pool, org, &w.id).await?.unwrap_or_default();
        v["worktree_cleanup_pending"] = json!(pending);
        // The list is the machine owner's; everyone polling this gets the totals.
        v["worktree_cleanup"] = cleanup.map_or(json!(null), |mut c| {
            if let Some(o) = c.as_object_mut() {
                o.remove("items");
            }
            c
        });
        let updated_from = db::updated_from(&state.pool, org, &w.id).await?;
        v["outdated"] = json!(db::is_outdated(&w.capabilities.version, &state.config.build, updated_from.as_deref()));
        // Its last update came back on the same build: nothing newer for how it installs.
        v["nothing_newer"] = json!(!w.capabilities.version.is_empty() && updated_from.as_deref() == Some(w.capabilities.version.as_str()));
        out.push(v);
    }
    Ok(Json(json!(out)))
}

/// Changing what's on a machine is the owner's call; org owners only step in for one nobody owns.
async fn may_look_after(state: &AppState, caller: &Caller, id: &str, action: &str) -> Result<(), ApiError> {
    match db::worker_owner(&state.pool, caller.org_id(), id).await? {
        Some(owner) if Some(owner) == caller.user_id() => Ok(()),
        None if caller.is_owner() => Ok(()),
        _ => Err(ApiError(StatusCode::FORBIDDEN, format!("only the machine's owner can {action} it"))),
    }
}

/// Ask a machine to list what a cleanup would do, or to remove the worktrees that were listed.
async fn request_worktree_cleanup(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Json(request): Json<WorktreeCleanupRequest>,
) -> Result<StatusCode, ApiError> {
    may_look_after(&state, &caller, &id, "clean up").await?;
    if matches!(&request, WorktreeCleanupRequest::Remove { ids } if ids.is_empty()) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "no worktrees to remove".into()));
    }
    if db::request_worktree_cleanup(&state.pool, caller.org_id(), &id, &request).await? {
        tracing::info!(worker = %id, "worktree cleanup requested");
        return Ok(StatusCode::ACCEPTED);
    }
    match db::worktree_cleanup(&state.pool, caller.org_id(), &id).await? {
        Some(_) => Err(ApiError(StatusCode::CONFLICT, "this machine is already cleaning up".into())),
        None => Err(ApiError(StatusCode::NOT_FOUND, "unknown machine".into())),
    }
}

/// The latest preview and cleanup, each worktree named by its task where this org knows it.
async fn worktree_cleanup_status(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> {
    may_look_after(&state, &caller, &id, "clean up").await?;
    let Some((pending, mut preview, mut cleanup)) = db::worktree_cleanup(&state.pool, caller.org_id(), &id).await? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "unknown machine".into()));
    };
    for list in [&mut preview, &mut cleanup].into_iter().flatten() {
        let Some(items) = list["items"].as_array_mut() else { continue };
        let ids: Vec<Uuid> = items.iter().filter_map(|i| i["root_id"].as_str()?.parse().ok()).collect();
        let titles = db::task_titles(&state.pool, caller.org_id(), &ids).await?;
        for item in items {
            if let Some(title) = item["root_id"].as_str().and_then(|r| r.parse().ok()).and_then(|r: Uuid| titles.get(&r)) {
                item["task"] = json!(title);
            }
        }
    }
    Ok(Json(json!({ "pending": pending, "preview": preview, "cleanup": cleanup })))
}

#[derive(Deserialize)]
struct CommandsQuery {
    /// A repo key (or folder name) whose project commands come first.
    #[serde(default)]
    repo: String,
}

/// The slash commands and skills Claude Code offers on a machine: `repo`'s own
/// first, then the machine's (built in, the user's and the plugins'). Only for
/// the machine's owner, as its repos are.
async fn worker_commands(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Query(q): Query<CommandsQuery>,
) -> Result<Json<Vec<sidefleet_core::SlashCommand>>, ApiError> {
    may_look_after(&state, &caller, &id, "see the commands of").await?;
    let Some(caps) = db::worker_capabilities(&state.pool, caller.org_id(), &id).await? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "unknown machine".into()));
    };
    Ok(Json(slash_commands(&caps, &q.repo)))
}

fn slash_commands(caps: &sidefleet_core::Capabilities, repo: &str) -> Vec<sidefleet_core::SlashCommand> {
    let project = if repo.is_empty() { None } else { caps.repos.iter().find(|r| r.name == repo).or_else(|| caps.repos.iter().find(|r| r.key() == repo)) };
    let machine = caps.agents.claude.as_ref().map(|c| c.commands.as_slice()).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    project.map(|r| r.commands.as_slice()).unwrap_or_default().iter().chain(machine).filter(|c| seen.insert(c.name.clone())).cloned().collect()
}

/// Ask a machine to update itself and restart when it is idle.
async fn request_update(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    may_look_after(&state, &caller, &id, "update").await?;
    if db::set_update_requested(&state.pool, caller.org_id(), &id, true).await? {
        tracing::info!(worker = %id, "update requested");
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(ApiError(StatusCode::NOT_FOUND, "unknown machine".into()))
    }
}

/// Forget a machine (frees a slot on the plan). It reappears if it heart-beats
/// again with a valid token; revoke its token to keep it out.
async fn delete_worker(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    own_or_org_owner(&state, &caller, &id).await?;
    let yours = caller.user_id().is_some() && db::worker_owner(&state.pool, caller.org_id(), &id).await? == caller.user_id();
    let token = sqlx::query_scalar::<_, String>("SELECT token_hash FROM workers WHERE org_id = $1 AND id = $2")
        .bind(caller.org_id())
        .bind(&id)
        .fetch_optional(&state.pool)
        .await?;
    if db::delete_worker(&state.pool, caller.org_id(), &id).await? {
        // Your own machine goes from each of your orgs it served (a live one comes back when it connects again).
        if let (true, Some(token)) = (yours, token) {
            sqlx::query(
                "DELETE FROM workers w WHERE w.id = $1 AND w.token_hash = $2
                   AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.org_id = w.org_id AND r.worker_id = w.id)",
            )
            .bind(&id)
            .bind(&token)
            .execute(&state.pool)
            .await?;
        }
        tracing::info!(worker = %id, "machine removed");
        Ok(StatusCode::NO_CONTENT)
    } else if db::worker_exists(&state.pool, caller.org_id(), &id).await? {
        Err(ApiError(StatusCode::CONFLICT, "a task is still running on this machine; stop it first".into()))
    } else {
        Err(ApiError(StatusCode::NOT_FOUND, "unknown machine".into()))
    }
}

/// Removing a machine is for its owner, or an owner of the org (to clean up after someone who left).
async fn own_or_org_owner(state: &AppState, caller: &Caller, worker: &str) -> Result<(), ApiError> {
    if caller.is_owner() {
        return Ok(());
    }
    match db::worker_owner(&state.pool, caller.org_id(), worker).await? {
        o if o == caller.user_id() => Ok(()),
        _ => Err(forbidden("only the machine's owner (or an owner of the org) can do that")),
    }
}

/// Hide a thread from the list (or bring it back). Any run of the thread may be named.
async fn archive_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<ArchiveRequest>,
) -> Result<Json<Run>, ApiError> {
    if !caller.is_owner() {
        own_thread(&state, &caller, id).await?;
    }
    let root = db::set_archived(&state.pool, caller.org_id(), id, req.archived).await?.ok_or_else(not_found)?;
    tracing::info!(run_id = %root.id, archived = req.archived, "thread archive set");
    state.inbox.signal(caller.org_id()); // archived tasks leave the inbox
    Ok(Json(root))
}

/// Keep a thread at the top of the list (or let it go back to its place). Any run of
/// the thread may be named. A pin is the thread's, so the whole org sees it, like an archive.
async fn pin_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<PinRequest>,
) -> Result<Json<Run>, ApiError> {
    if !caller.is_owner() {
        own_thread(&state, &caller, id).await?;
    }
    let root = db::set_pinned(&state.pool, caller.org_id(), id, req.pinned).await?.ok_or_else(not_found)?;
    tracing::info!(run_id = %root.id, pinned = req.pinned, "thread pin set");
    Ok(Json(root))
}

/// Snoozes last at most this long.
const MAX_SNOOZE_DAYS: i64 = 366;

/// Hide a thread from the list and the inbox until a time (or wake it now). Any run
/// of the thread may be named. A reply, or the thread starting to wait on you after
/// it was snoozed, wakes it early.
async fn snooze_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<SnoozeRequest>,
) -> Result<Json<Run>, ApiError> {
    if let Some(until) = req.until {
        let now = chrono::Utc::now();
        if until <= now {
            return Err(ApiError(StatusCode::BAD_REQUEST, "until must be in the future".into()));
        }
        if until > now + chrono::Duration::days(MAX_SNOOZE_DAYS) {
            return Err(ApiError(StatusCode::BAD_REQUEST, format!("a snooze lasts at most {MAX_SNOOZE_DAYS} days")));
        }
    }
    if !caller.is_owner() {
        own_thread(&state, &caller, id).await?;
    }
    let root = db::set_snoozed(&state.pool, caller.org_id(), id, req.until).await?.ok_or_else(not_found)?;
    tracing::info!(run_id = %root.id, until = ?req.until, "thread snooze set");
    state.inbox.signal(caller.org_id()); // snoozed tasks leave the inbox until they wake
    Ok(Json(root))
}

/// Change a thread's automatic review setting. Any run of the thread may be named.
/// Returns the thread's root run.
async fn set_run_review(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<SetReviewRequest>,
) -> Result<Json<Run>, ApiError> {
    let root = own_thread(&state, &caller, id).await?;
    let setting = crate::review::parse_setting(&req.review).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    if !matches!(setting, crate::review::ReviewSetting::Off) {
        let thread = db::thread_runs(&state.pool, caller.org_id(), root.id).await?;
        let work_mode = thread
            .iter()
            .rev()
            .find(|r| r.kind == "agent" && r.review_of.is_none())
            .or_else(|| thread.last())
            .and_then(|r| r.permission_mode.as_deref());
        check_full_access(&caller, work_mode)?;
    }
    let root = db::set_review(&state.pool, caller.org_id(), id, setting.to_stored()).await?.ok_or_else(not_found)?;
    tracing::info!(run_id = %root.id, review = ?root.review, "thread review setting set");
    Ok(Json(root))
}

/// Start a cross-model review now on a finished thread whose latest work run succeeded.
/// Works regardless of the thread's review setting and does not change it.
async fn start_run_review(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let req: StartReviewRequest = if body.iter().all(u8::is_ascii_whitespace) {
        StartReviewRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("invalid body: {e}")))?
    };
    let focus = crate::review::clean_focus(req.focus.as_deref()).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    let root = own_thread(&state, &caller, id).await?;
    let org = caller.org_id();

    // Lock the thread's root row so a double-tap or concurrent auto-review cannot queue two reviews.
    let mut tx = state.pool.begin().await?;
    let Some(root) = db::lock_run(&mut tx, Some(org), root.id).await? else {
        return Err(not_found());
    };
    let thread = db::thread_runs_tx(&mut tx, org, root.id).await?;
    let Some(latest) = thread.last() else {
        return Err(not_found());
    };
    if !latest.status.is_terminal() {
        return Err(ApiError(StatusCode::CONFLICT, "the thread is still running; wait for it to finish or stop it".into()));
    }
    let Some(work_run) = thread.iter().rev().find(|r| r.kind == "agent" && r.review_of.is_none()) else {
        return Err(ApiError(StatusCode::CONFLICT, "this thread has no work run to review".into()));
    };
    if work_run.status != RunStatus::Succeeded {
        return Err(ApiError(StatusCode::CONFLICT, "the latest work run didn't succeed, so there is nothing to review".into()));
    }
    let review_count = thread.iter().filter(|r| r.review_of.is_some()).count();
    if review_count >= crate::review::MAX_REVIEWS {
        return Err(ApiError(
            StatusCode::CONFLICT,
            format!("this thread has already been reviewed {} times", crate::review::MAX_REVIEWS),
        ));
    }
    let Some(worker_id) = work_run.worker_id.as_deref().or_else(|| thread.iter().rev().find_map(|r| r.worker_id.as_deref())) else {
        return Err(ApiError(StatusCode::CONFLICT, "no machine has run this task yet".into()));
    };
    let (machine_name, caps) = crate::review::worker_info(&state.pool, org, worker_id)
        .await?
        .unwrap_or_else(|| (worker_id.to_string(), sidefleet_core::Capabilities::default()));
    let (available, limited, suspended) = crate::review::runnable_reviewers(&state.pool, org, worker_id, &caps).await?;

    let picked = match req.agent.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw_agent) => {
            let agent = parse_agent(Some(raw_agent))?;
            if agent == work_run.agent {
                return Err(ApiError(
                    StatusCode::BAD_REQUEST,
                    format!("{} did the work; pick a different agent to review it", agent.display_name()),
                ));
            }
            let model = match req.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(m) => {
                    agent.check_model(m).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
                    m.to_string()
                }
                None => db::default_model(agent).to_string(),
            };
            let effort = check_effort(agent, req.effort.as_deref())?.map(str::to_string);
            if !available.contains(&agent) {
                if crate::review::is_agent_signed_out(&caps, agent) {
                    return Err(ApiError(
                        StatusCode::BAD_REQUEST,
                        format!("{} is signed out on {worker_id}; sign it in or pick another agent", agent.display_name()),
                    ));
                }
                if limited.iter().any(|l| l == agent.as_str()) {
                    return Err(ApiError(
                        StatusCode::BAD_REQUEST,
                        format!("{} is at its usage limit on {worker_id}; try again later or pick another agent", agent.display_name()),
                    ));
                }
                if suspended.iter().any(|s| s == agent.as_str()) {
                    return Err(ApiError(
                        StatusCode::BAD_REQUEST,
                        format!("{} is suspended on {worker_id}; reactivate it or pick another agent", agent.display_name()),
                    ));
                }
                return Err(ApiError(
                    StatusCode::BAD_REQUEST,
                    format!("{worker_id} doesn't have {}; the thread's files are there, so pick an agent installed on it", agent.as_str()),
                ));
            }
            crate::review::PickedReviewer {
                agent,
                model,
                effort,
                wanted: agent,
                fell_back: false,
            }
        }
        None => {
            let (_, pairing) = crate::review::project_setting(&state.pool, org, &root.repo).await?;
            let mut p = match crate::review::pick_reviewer(work_run.agent, &crate::review::ReviewSetting::Auto, pairing.as_ref(), &available) {
                crate::review::PickOutcome::Picked(p) => p,
                crate::review::PickOutcome::NoOtherAgent { .. } => {
                    return Err(ApiError(StatusCode::BAD_REQUEST, format!("{machine_name} has no other agent to review with")));
                }
            };
            if let Some(m) = req.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                p.agent.check_model(m).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
                p.model = m.to_string();
            }
            if let Some(e) = check_effort(p.agent, req.effort.as_deref())? {
                p.effort = Some(e.to_string());
            }
            p
        }
    };

    let effective_mode = crate::review::effective_permission_mode(work_run.permission_mode.as_deref(), picked.agent);
    check_full_access(&caller, effective_mode)?;
    check_run_limit(&state, &caller).await?;

    let base_ref = match root.room_id {
        Some(room_id) => crate::rooms::get(&state.pool, org, room_id)
            .await?
            .filter(|r| r.integrated_at.is_some())
            .map(|r| r.branch),
        None => None,
    };
    let work_messages = crate::review::work_messages(&thread);
    let reviewer_agent = picked.agent;
    match crate::review::start_review_tx(
        &mut tx,
        org,
        crate::review::StartReview {
            work_run: work_run.clone(),
            reviewer: picked,
            permission_mode: work_run.permission_mode.clone(),
            created_by: caller.user_id(),
            machine_name,
            base_ref,
            work_messages,
            focus,
        },
    )
    .await?
    {
        crate::review::StartOutcome::Started(run, evs) => {
            tx.commit().await?;
            tag_run(&state, &caller, run.id).await?;
            for ev in evs {
                state.events.publish(ev);
            }
            tracing::info!(run_id = %run.id, review_of = %work_run.id, agent = %reviewer_agent, "manual review queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        crate::review::StartOutcome::Rejected(FollowUpOutcome::NotFound) => Err(not_found()),
        crate::review::StartOutcome::Rejected(FollowUpOutcome::QueueFull) => {
            Err(ApiError(StatusCode::CONFLICT, format!("{} messages are already waiting; wait for them or stop some", db::MAX_QUEUED_MESSAGES)))
        }
        crate::review::StartOutcome::Rejected(FollowUpOutcome::BadModel(e)) => Err(ApiError(StatusCode::BAD_REQUEST, e)),
        crate::review::StartOutcome::Rejected(FollowUpOutcome::AgentMissing(w)) => Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("{w} doesn't have {}; the thread's files are there, so pick an agent installed on it", reviewer_agent.as_str()),
        )),
        crate::review::StartOutcome::Rejected(FollowUpOutcome::Created(..)) => unreachable!(),
    }
}

// ---- tool approvals ("Ask me") ----

/// Every approval the run asked for, oldest first.
async fn list_approvals(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<Vec<Approval>>, ApiError> {
    if db::get_run(&state.pool, caller.org_id(), id).await?.is_none() {
        return Err(not_found());
    }
    Ok(Json(crate::approvals::list(&state.pool, caller.org_id(), id).await?))
}

async fn approve_tool(state: State<AppState>, caller: Extension<Caller>, path: Path<(Uuid, Uuid)>, body: axum::body::Bytes) -> Result<Json<Approval>, ApiError> {
    decide_tool(state, caller, path, body, true).await
}

async fn deny_tool(state: State<AppState>, caller: Extension<Caller>, path: Path<(Uuid, Uuid)>, body: axum::body::Bytes) -> Result<Json<Approval>, ApiError> {
    decide_tool(state, caller, path, body, false).await
}

/// Approve or deny a tool call the agent is waiting on. The body (`{message?}`) is optional.
async fn decide_tool(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((id, approval)): Path<(Uuid, Uuid)>,
    body: axum::body::Bytes,
    approve: bool,
) -> Result<Json<Approval>, ApiError> {
    // A policy's approval is decided by those with approval rights (org owners, the agent's
    // owner); an "Ask me" one by the thread's creator, whose machine runs the tool call.
    match crate::approvals::get_org(&state.pool, caller.org_id(), approval).await? {
        Some(a) if a.kind == "policy" => {
            if !a.decidable_by(caller.user_id(), caller.is_owner()) {
                return Err(forbidden("only org owners and the agent's owner can decide what a policy holds for approval"));
            }
        }
        _ => {
            own_thread(&state, &caller, id).await?;
        }
    }
    let req: DecideApprovalRequest = if body.iter().all(u8::is_ascii_whitespace) {
        DecideApprovalRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("invalid body: {e}")))?
    };
    let by = crate::control::audit::Actor::caller(&caller);
    let outcome = crate::approvals::decide(&state.pool, caller.org_id(), id, approval, approve, &by, req.message.as_deref()).await?;
    let (status, msg) = match outcome {
        DecideOutcome::Decided(a, ev) => {
            state.events.publish(ev);
            tracing::info!(run_id = %id, approval = %approval, tool = %a.tool_name, approved = approve, "tool call decided");
            crate::chat_updates::approval_decided(&state, caller.org_id(), &a, caller.token);
            return Ok(Json(a));
        }
        DecideOutcome::NotFound => return Err(ApiError(StatusCode::NOT_FOUND, "approval not found".into())),
        DecideOutcome::AlreadyDecided(a) => (StatusCode::CONFLICT, format!("this tool call was already {}", a.status.as_str())),
        DecideOutcome::Expired(_, ev) => {
            ev.into_iter().for_each(|e| state.events.publish(e));
            (StatusCode::GONE, "too late: the wait for a decision ran out and the tool call was denied".to_string())
        }
        DecideOutcome::RunEnded(_, ev) => {
            ev.into_iter().for_each(|e| state.events.publish(e));
            (StatusCode::CONFLICT, "the run is no longer running".to_string())
        }
        // Only approvals without a run end these ways, and this route is a run's.
        DecideOutcome::DecidedDetached | DecideOutcome::AlreadyDecidedDetached(_) | DecideOutcome::ExpiredDetached => {
            return Err(ApiError(StatusCode::NOT_FOUND, "approval not found".into()));
        }
    };
    Err(ApiError(status, msg))
}

#[derive(Deserialize)]
struct UpdateAck {
    id: String,
}

/// The worker is about to update: clear the flag so it is not asked again.
async fn update_ack(
    State(state): State<AppState>,
    Extension(w): Extension<WorkerAuth>,
    Json(req): Json<UpdateAck>,
) -> Result<StatusCode, ApiError> {
    if !db::worker_owns_token(&state.pool, w.org, &req.id, &w.token_hash).await? {
        return Err(ApiError(StatusCode::NOT_FOUND, "worker not registered".into()));
    }
    // It may have been asked from any of the orgs it serves. Remember the build it updates
    // from: back on the same one, the update had nothing newer for it.
    sqlx::query(
        "UPDATE workers SET update_requested = false, updated_from = NULLIF(capabilities->>'version', '')
          WHERE id = $1 AND token_hash = $2 AND org_id = ANY($3)",
    )
        .bind(&req.id)
        .bind(&w.token_hash)
        .bind(&w.orgs)
        .execute(&state.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WorktreeCleanupDone {
    id: String,
    result: WorktreeCleanupResult,
}

/// The worker finished a preview or a cleanup: keep what it found and stop asking.
async fn worktree_cleanup_done(
    State(state): State<AppState>,
    Extension(w): Extension<WorkerAuth>,
    Json(req): Json<WorktreeCleanupDone>,
) -> Result<StatusCode, ApiError> {
    if !db::worker_owns_token(&state.pool, w.org, &req.id, &w.token_hash).await? {
        return Err(ApiError(StatusCode::NOT_FOUND, "worker not registered".into()));
    }
    db::finish_worktree_cleanup(&state.pool, &w.orgs, &req.id, &w.token_hash, &req.result).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AddedRepos {
    added: Vec<String>,
}

/// The repos the developer chose to show in the composer (out of everything the machines report).
async fn get_added_repos(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!({ "added": db::list_added_repos(&state.pool, caller.org_id()).await? })))
}

async fn put_added_repos(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(req): Json<AddedRepos>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut names: Vec<String> = req.added.into_iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
    names.sort();
    names.dedup();
    if names.len() > 1000 || names.iter().any(|n| n.len() > 512) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "too many or too long repo names".into()));
    }
    db::set_added_repos(&state.pool, caller.org_id(), &names).await?;
    Ok(Json(json!({ "added": names })))
}

#[derive(Deserialize)]
struct EventsQuery {
    /// Start replay from this seq (default 0). `Last-Event-ID` takes precedence.
    from: Option<i64>,
}

/// SSE: replays stored events from `from`/`Last-Event-ID + 1`, then streams
/// live ones. Each event's `id` is its seq, so browsers resume on reconnect.
/// Between them come `assistant_live` frames without an id: the text the agent
/// is writing, which the next stored `assistant_text` replaces.
/// Ends with an `end` event once the run reaches a terminal status.
async fn run_events_sse(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Query(q): Query<EventsQuery>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let run = db::get_run(&state.pool, caller.org_id(), id).await?.ok_or_else(not_found)?;
    let from = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
        .map(|last| last + 1)
        .or(q.from)
        .unwrap_or(0)
        .max(0);

    // Subscribe before reading history so nothing is missed in between.
    let mut rx = state.events.subscribe(id);
    let pool = state.pool.clone();
    let initially_terminal = run.status.is_terminal();

    let stream = async_stream::stream! {
        let mut next_seq = from;
        let history = match db::events_since(&pool, id, next_seq).await {
            Ok(h) => h,
            Err(e) => {
                tracing::error!(error = %e, "history fetch failed");
                yield Ok(Event::default().event("error").data("history fetch failed"));
                return;
            }
        };
        let mut terminal = initially_terminal;
        for ev in history {
            next_seq = ev.seq + 1;
            terminal |= is_terminal_event(&ev);
            yield Ok(to_sse(&ev));
        }
        if terminal {
            yield Ok(Event::default().event("end").data("run finished"));
            return;
        }
        loop {
            match rx.recv().await {
                Ok(Update::Live(text)) => yield Ok(live_sse(id, &text)),
                Ok(Update::Event(ev)) => {
                    if ev.seq < next_seq {
                        continue; // already replayed from history
                    }
                    if ev.seq > next_seq {
                        // A gap: fetch what we missed from the database.
                        if let Ok(missing) = db::events_since(&pool, id, next_seq).await {
                            for m in missing.into_iter().filter(|m| m.seq < ev.seq) {
                                yield Ok(to_sse(&m));
                            }
                        }
                    }
                    next_seq = ev.seq + 1;
                    let t = is_terminal_event(&ev);
                    yield Ok(to_sse(&ev));
                    if t {
                        // Drain any post-status events already committed (such as `review_skipped`).
                        if let Ok(trailing) = db::events_since(&pool, id, next_seq).await {
                            for m in trailing {
                                yield Ok(to_sse(&m));
                            }
                        }
                        yield Ok(Event::default().event("end").data("run finished"));
                        return;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    if let Ok(missing) = db::events_since(&pool, id, next_seq).await {
                        let mut saw_terminal = false;
                        for m in missing {
                            next_seq = m.seq + 1;
                            saw_terminal |= is_terminal_event(&m);
                            yield Ok(to_sse(&m));
                        }
                        if saw_terminal {
                            yield Ok(Event::default().event("end").data("run finished"));
                            return;
                        }
                    }
                }
                Err(RecvError::Closed) => {
                    // Sender dropped after a terminal event; drain anything left.
                    if let Ok(missing) = db::events_since(&pool, id, next_seq).await {
                        for m in missing {
                            yield Ok(to_sse(&m));
                        }
                    }
                    yield Ok(Event::default().event("end").data("run finished"));
                    return;
                }
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new().interval(Duration::from_secs(10)).text("keep-alive"),
    ))
}

fn is_terminal_event(ev: &RunEvent) -> bool {
    ev.kind == "status"
        && ev
            .payload
            .get("status")
            .and_then(|s| s.as_str())
            .and_then(RunStatus::parse)
            .map(|s| s.is_terminal())
            .unwrap_or(false)
}

/// Shaped like a stored event so the page handles both alike, but with no seq.
fn live_sse(run_id: Uuid, text: &str) -> Event {
    let data = json!({"run_id": run_id, "kind": LIVE_TEXT, "payload": {"text": text}, "at": chrono::Utc::now()});
    Event::default().event(LIVE_TEXT).data(data.to_string())
}

fn to_sse(ev: &RunEvent) -> Event {
    Event::default()
        .id(ev.seq.to_string())
        .event(ev.kind.clone())
        .data(serde_json::to_string(ev).unwrap_or_default())
}

// ---- worker API ----

async fn register_worker(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Json(req): Json<RegisterWorkerRequest>,
) -> Result<Json<sidefleet_core::Worker>, ApiError> {
    if req.id.trim().is_empty() || req.id.len() > 128 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "worker id must be 1-128 chars".into()));
    }
    if let Some(l) = tenancy::org_limits(&state.pool, auth.org).await? {
        if !db::worker_exists(&state.pool, auth.org, &req.id).await? && db::count_workers(&state.pool, auth.org).await? >= l.machines {
            return Err(ApiError(
                StatusCode::PAYMENT_REQUIRED,
                format!("this org's plan allows {}; remove one on the Machines page or upgrade", sidefleet_core::plural(l.machines as u64, "machine")),
            ));
        }
    }
    let Some(w) = db::upsert_worker(&state.pool, auth.org, &req.id, &req.display_name, &auth.token_hash, &req.capabilities).await? else {
        return Err(ApiError(StatusCode::CONFLICT, format!("a teammate's machine is already registered as {}; pick another machine id (--id)", req.id)));
    };
    let serves = db::sync_worker(&state.pool, auth.org, &auth.orgs, &req.id, &auth.token_hash, true).await?;
    let auth = as_machine(&state, &auth, &req.id).await?;
    tracing::info!(worker = %w.id, org = %auth.org, also_in = serves, repos = w.capabilities.repos.len(), "worker registered");
    // Its agents join the inventory of each org it serves.
    crate::control::agents::discover_machine(&state.pool, &auth.orgs, &req.id, &req.capabilities).await?;
    // An agent signed out from the start: the bell says so before any task runs into it.
    if !req.capabilities.signed_out.is_empty() {
        for org in &auth.orgs {
            crate::inbox::machines_changed(&state, *org).await?;
        }
    }
    for org in &auth.orgs {
        for ev in db::reconcile_worker_runs(&state.pool, *org, &req.id, &req.active_runs, 0).await? {
            tracing::warn!(run_id = %ev.run_id, worker = %req.id, "run lost by worker restart; marked finished");
            state.events.publish(ev);
        }
    }
    Ok(Json(w))
}

/// Grace window before a heartbeat may reconcile a running run missing from `active_runs`:
/// covers an in-flight heartbeat sent just before `claim` returned on the worker (2x the 15s beat).
const HEARTBEAT_RECONCILE_GRACE_SECS: i64 = 30;

async fn heartbeat(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Json(req): Json<HeartbeatRequest>,
) -> Result<Json<HeartbeatResponse>, ApiError> {
    // Whether its signed-out agents change with this beat (a recheck found one signed in).
    let before = db::signed_out_agents(&state.pool, auth.org, &req.id).await?;
    if db::heartbeat(&state.pool, auth.org, &req.id, &auth.token_hash, &req.capabilities).await? {
        let mut now: Vec<String> = req.capabilities.signed_out.iter().map(|s| s.agent.as_str().to_string()).collect();
        let mut was = before;
        now.sort();
        was.sort();
        if now != was {
            for org in &auth.orgs {
                crate::inbox::machines_changed(&state, *org).await?;
            }
        }
        // Its owner's other orgs see it too (and pick it up in an org they've just joined).
        db::sync_worker(&state.pool, auth.org, &auth.orgs, &req.id, &auth.token_hash, false).await?;
        let auth = as_machine(&state, &auth, &req.id).await?;
        for org in &auth.orgs {
            for ev in db::reconcile_worker_runs(&state.pool, *org, &req.id, &req.active_runs, HEARTBEAT_RECONCILE_GRACE_SECS).await? {
                tracing::warn!(run_id = %ev.run_id, worker = %req.id, "run no longer executing on its worker; marked finished");
                state.events.publish(ev);
            }
        }
        Ok(Json(HeartbeatResponse {
            server_version: state.config.build.clone(),
            update_requested: db::update_requested(&state.pool, &auth.orgs, &req.id).await?,
            worktree_cleanup: db::pending_worktree_cleanup(&state.pool, &auth.orgs, &req.id).await?,
            check_prs: {
                let mut prs = Vec::new();
                for org in &auth.orgs {
                    prs.extend(db::prs_to_check(&state.pool, *org, &req.id).await?);
                }
                prs
            },
            finished_runs: db::finished_runs(&state.pool, &auth.orgs, &req.id, &req.active_runs).await?,
            accepts_gzip: true,
            list_pull_requests: db::list_prs_due(&state.pool, &auth.orgs, &req.id).await?,
            new_repos: if req.capabilities.new_repos_root.is_some() {
                crate::new_repos::take(&state.pool, &auth.orgs, &req.id).await?
            } else {
                vec![]
            },
            sign_ins: if req.capabilities.can_sign_in { state.sign_ins.take_jobs(&auth.orgs, &req.id) } else { vec![] },
            titles: if req.capabilities.can_write_titles { state.retitles.take_jobs(&auth.orgs, &req.id) } else { vec![] },
        }))
    } else {
        // Unknown worker (e.g. control plane restarted with a fresh DB): tell it to re-register.
        Err(ApiError(StatusCode::NOT_FOUND, "worker not registered".into()))
    }
}

/// A claim `kinds` entry: the worker also takes new projects to make, answered with 202 and
/// `{"new_repos": [...]}` in place of a run.
pub const NEW_REPO_KIND: &str = "new_repo";
/// A claim `kinds` entry: the worker also takes thread titles to write again, answered with
/// 202 and `{"titles": [...]}`.
pub const TITLE_KIND: &str = "title";

async fn claim_run(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Json(req): Json<ClaimRequest>,
) -> Result<Response, ApiError> {
    let auth = as_machine(&state, &auth, &req.worker_id).await?;
    // Workers that make new projects take them here too: at once, when they are waiting for work.
    let takes_new_repos = req.kinds.iter().any(|k| k == NEW_REPO_KIND);
    // And sign-ins the page asked for.
    let takes_sign_ins = req.kinds.iter().any(|k| k == "sign_in");
    // And titles to write again.
    let takes_titles = req.kinds.iter().any(|k| k == TITLE_KIND);
    let takes_budgets = req.kinds.iter().any(|k| k == sidefleet_core::BUDGET_OPENROUTER_KIND);
    if req.repos.is_empty() && !takes_new_repos && !takes_sign_ins && !takes_titles && !takes_budgets {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    // Workers from before multi-agent support only run Claude Code.
    let agents = if req.agents.is_empty() { vec![Agent::Claude.as_str().to_string()] } else { req.agents.clone() };
    // Workers from before restores and forks only run plain agent runs.
    let kinds = if req.kinds.is_empty() { vec!["agent".to_string()] } else { req.kinds.clone() };
    // A long poll: subscribe before the first look, so a run queued in between still wakes us.
    let wait = Duration::from_secs(req.wait_secs.unwrap_or(0).min(MAX_CLAIM_WAIT_SECS));
    let deadline = tokio::time::Instant::now() + wait;
    // It serves its owner's tasks in each of their orgs: wake on any of them.
    let mut wakes: Vec<_> = auth.orgs.iter().map(|o| state.claims.subscribe(*o)).collect();
    loop {
        if takes_sign_ins && state.sign_ins.has_jobs(&auth.orgs, &req.worker_id) {
            let jobs = state.sign_ins.take_jobs(&auth.orgs, &req.worker_id);
            if !jobs.is_empty() {
                return Ok((StatusCode::ACCEPTED, Json(json!({ "sign_ins": jobs }))).into_response());
            }
        }
        if takes_titles && state.retitles.has_jobs(&auth.orgs, &req.worker_id) {
            let jobs = state.retitles.take_jobs(&auth.orgs, &req.worker_id);
            if !jobs.is_empty() {
                return Ok((StatusCode::ACCEPTED, Json(json!({ "titles": jobs }))).into_response());
            }
        }
        if takes_budgets {
            let jobs = crate::budgets::take_jobs(&state.pool, &auth.orgs, &req.worker_id).await?;
            if !jobs.is_empty() {
                return Ok((StatusCode::ACCEPTED, Json(json!({ "budget_jobs": jobs }))).into_response());
            }
        }
        if takes_new_repos {
            let jobs = crate::new_repos::take(&state.pool, &auth.orgs, &req.worker_id).await?;
            if !jobs.is_empty() {
                return Ok((StatusCode::ACCEPTED, Json(json!({ "new_repos": jobs }))).into_response());
            }
        }
        for org in &auth.orgs {
            if req.repos.is_empty() {
                break;
            }
            let max_running = tenancy::org_limits(&state.pool, *org).await?.map(|l| l.parallel_runs);
            // A suspended agent gets no new tasks, nor one whose sign-in expired here.
            let suspended = crate::control::agents::suspended_kinds(&state.pool, *org, &req.worker_id).await?;
            let signed_out = db::signed_out_agents(&state.pool, *org, &req.worker_id).await?;
            let org_agents: Vec<String> = agents.iter().filter(|a| !suspended.contains(a) && !signed_out.contains(a)).cloned().collect();
            if org_agents.is_empty() {
                continue;
            }
            let claimed =
                db::claim_run(&state.pool, *org, &req.worker_id, &req.repos, &req.busy_repos, &org_agents, req.slots.as_ref(), &kinds, max_running)
                    .await?;
            for ev in claimed.failed {
                tracing::warn!(run_id = %ev.run_id, "queued message could not start on this machine; failed");
                state.events.publish(ev);
            }
            if let Some((mut run, ev)) = claimed.run {
                state.events.publish(ev);
                tracing::info!(run_id = %run.id, worker = %req.worker_id, org = %org, "run claimed");
                run_started(&state, *org, &req.worker_id, &run).await;
                // Whether the worker checks this run's tool calls, and how.
                run.enforcement = Some(crate::control::mode::get(&state.pool, *org).await?.as_str().to_string());
                return Ok(Json(run).into_response());
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline || state.claims.is_closed() {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        // Also look again every few seconds: some runs become claimable by time alone
        // (the least-busy grace, a failover exclusion or a usage limit running out).
        let recheck = tokio::time::sleep_until(deadline.min(now + CLAIM_RECHECK));
        tokio::pin!(recheck);
        let woken = futures::future::select_all(wakes.iter_mut().map(|w| Box::pin(w.changed())));
        tokio::select! {
            (r, _, _) = woken => if r.is_err() { (&mut recheck).await },
            _ = &mut recheck => {}
        }
    }
}

async fn report_prs(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Json(req): Json<sidefleet_core::PrReports>,
) -> Result<StatusCode, ApiError> {
    let auth = as_machine(&state, &auth, &req.worker_id).await?;
    if req.prs.len() > 100 || req.prs.iter().any(|r| !matches!(r.pr.state.as_str(), "open" | "merged" | "closed") || !r.pr.url.starts_with("https://")) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad pull request report".into()));
    }
    let prs: Vec<_> = req.prs.into_iter().map(|r| sidefleet_core::PrReport { thread: r.thread, pr: r.pr.cleaned() }).collect();
    for org in &auth.orgs {
        db::record_prs(&state.pool, *org, &req.worker_id, &prs).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// What a machine found for the Pull requests page. Links that aren't `https` and
/// overlong text are cut; a few hundred pull requests is plenty.
async fn report_authored_prs(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Json(req): Json<sidefleet_core::AuthoredPrsReport>,
) -> Result<StatusCode, ApiError> {
    let auth = as_machine(&state, &auth, &req.worker_id).await?;
    let cut = |s: String, n: usize| s.chars().take(n).collect::<String>();
    let prs: Vec<_> = req
        .prs
        .into_iter()
        .filter(|p| p.url.starts_with("https://") && matches!(p.state.as_str(), "open" | "merged" | "closed"))
        .take(1200)
        .map(|mut p| {
            p.title = cut(p.title, 300);
            p.repo = cut(p.repo, 200);
            p.head = cut(p.head, 255);
            p.base = cut(p.base, 255);
            p.author = cut(p.author, 100);
            let cleaned = sidefleet_core::PullRequest { url: String::new(), number: 0, state: String::new(), review: p.review.take(), checks: p.checks.take(), ..Default::default() }.cleaned();
            p.review = cleaned.review;
            p.checks = cleaned.checks;
            p
        })
        .collect();
    let error = req.error.map(|e| cut(sidefleet_core::redact::redact(&e), 500));
    db::record_authored_prs(&state.pool, &auth.orgs, &req.worker_id, &prs, error.as_deref()).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WorkerQuery {
    worker_id: String,
}

/// The org of run `id`, if it is in one the machine serves; other runs read as missing.
async fn run_org(state: &AppState, auth: &WorkerAuth, id: Uuid) -> Result<Uuid, ApiError> {
    sqlx::query_scalar::<_, Uuid>("SELECT org_id FROM runs WHERE id = $1 AND org_id = ANY($2)")
        .bind(id)
        .bind(&auth.orgs)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(not_found)
}

/// A worker acting on a run names itself; its token must be the one that machine registered with,
/// or another member's token could write to, finish or ask approvals in someone else's runs.
/// Returns the token acting as that machine: only the orgs where it is that machine's.
async fn worker_is(state: &AppState, auth: &WorkerAuth, worker_id: &str) -> Result<WorkerAuth, ApiError> {
    auth.for_machine(&state.pool, worker_id).await?.ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "this token doesn't belong to that machine".into()))
}

/// The token acting as machine `id`, or 404 when no machine is registered as `id` with it.
async fn as_machine(state: &AppState, auth: &WorkerAuth, id: &str) -> Result<WorkerAuth, ApiError> {
    auth.for_machine(&state.pool, id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "worker not registered".into()))
}

async fn post_events(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Query(q): Query<WorkerQuery>,
    Json(req): Json<PostEventsRequest>,
) -> Result<Json<RunControl>, ApiError> {
    if req.events.len() > 1000 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "too many events in one batch".into()));
    }
    let auth = worker_is(&state, &auth, &q.worker_id).await?;
    let org = run_org(&state, &auth, id).await?;
    match db::append_events(&state.pool, org, id, &q.worker_id, &req.events).await? {
        AppendOutcome::Appended(stored, run) => {
            for ev in stored {
                state.events.publish(ev);
            }
            Ok(Json(RunControl { status: run.status, stop_requested: run.stop_requested }))
        }
        AppendOutcome::NotFound => Err(not_found()),
        AppendOutcome::NotOwner => Err(ApiError(StatusCode::FORBIDDEN, "run belongs to another worker".into())),
        AppendOutcome::NotRunning(run) => {
            Ok(Json(RunControl { status: run.status, stop_requested: true }))
        }
    }
}

/// The text the agent is writing, passed straight to whoever follows the run:
/// never stored, as the `assistant_text` event that ends it is.
async fn post_live_text(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Query(q): Query<WorkerQuery>,
    Json(req): Json<LiveTextRequest>,
) -> Result<StatusCode, ApiError> {
    // Redaction can lengthen the text a little.
    if req.text.len() > 2 * LIVE_TEXT_MAX_BYTES {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "live text too long".into()));
    }
    // Most of the time nobody is looking: skip the database.
    if !state.events.watched(id) {
        return Ok(StatusCode::NO_CONTENT);
    }
    let auth = worker_is(&state, &auth, &q.worker_id).await?;
    let run = db::get_run(&state.pool, run_org(&state, &auth, id).await?, id).await?.ok_or_else(not_found)?;
    if run.worker_id.as_deref() != Some(q.worker_id.as_str()) {
        return Err(ApiError(StatusCode::FORBIDDEN, "run belongs to another worker".into()));
    }
    if run.status == RunStatus::Running {
        state.events.publish_live(id, sidefleet_core::redact(&req.text));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn run_control(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
) -> Result<Json<RunControl>, ApiError> {
    let run = db::get_run(&state.pool, run_org(&state, &auth, id).await?, id).await?.ok_or_else(not_found)?;
    Ok(Json(RunControl {
        status: run.status,
        stop_requested: run.stop_requested || run.status.is_terminal(),
    }))
}

/// The worker's agent wants to use a tool the permission mode leaves to the person:
/// store the question and show it on the page. The worker then polls for the answer.
async fn request_approval(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Query(q): Query<WorkerQuery>,
    Json(mut req): Json<ApprovalRequest>,
) -> Result<(StatusCode, Json<Approval>), ApiError> {
    req.timeout_secs = Some(state.config.approval_wait(req.timeout_secs));
    if req.tool_name.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "tool_name must not be empty".into()));
    }
    let auth = worker_is(&state, &auth, &q.worker_id).await?;
    let org = run_org(&state, &auth, id).await?;
    let run = db::get_run(&state.pool, org, id).await?.ok_or_else(not_found)?;
    let agent = crate::control::agents::ensure_discovered(&state.pool, org, &q.worker_id, run.agent, &run.model).await?;
    let hold = crate::approvals::Hold {
        kind: "ask",
        agent_id: Some(agent),
        context: crate::control::gateway::run_context(&run),
        ..Default::default()
    };
    match crate::approvals::request(&state.pool, org, id, &q.worker_id, &req, &hold).await? {
        RequestOutcome::Created(a, ev) => {
            state.events.publish(ev);
            tracing::info!(run_id = %id, approval = %a.id, tool = %a.tool_name, "tool call waiting for approval");
            crate::chat_updates::approval_requested(&state, org, &a);
            Ok((StatusCode::CREATED, Json(*a)))
        }
        RequestOutcome::NotFound => Err(not_found()),
        RequestOutcome::NotOwner => Err(ApiError(StatusCode::FORBIDDEN, "run belongs to another worker".into())),
        RequestOutcome::NotRunning => Err(ApiError(StatusCode::CONFLICT, "the run is not running".into())),
    }
}

/// The approval as it stands. Past its deadline it expires; once its run ends it is cancelled.
async fn poll_approval(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path((id, approval)): Path<(Uuid, Uuid)>,
) -> Result<Json<Approval>, ApiError> {
    let (a, ev) = crate::approvals::poll(&state.pool, run_org(&state, &auth, id).await?, id, approval, chrono::Utc::now())
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "approval not found".into()))?;
    if let Some(ev) = ev {
        state.events.publish(ev);
    }
    Ok(Json(a))
}

/// A run started on a machine: its agent is in the inventory and active.
async fn run_started(state: &AppState, org: Uuid, worker_id: &str, run: &Run) {
    let agent = match crate::control::agents::ensure_discovered(&state.pool, org, worker_id, run.agent, &run.model).await {
        Ok(a) => a,
        Err(e) => return tracing::warn!(error = %e, "recording the run's agent failed"),
    };
    let _ = crate::control::agents::touch(&state.pool, agent).await;
    crate::control::activity::record_quietly(
        &state.pool,
        org,
        crate::control::activity::NewEvent {
            agent_id: Some(agent),
            run_id: Some(run.id),
            kind: "task_started",
            tool: "task".into(),
            action: run.task.lines().next().unwrap_or_default().chars().take(300).collect(),
            context: crate::control::gateway::run_context(run),
            outcome: "started",
            ..Default::default()
        },
    )
    .await;
}

async fn run_ended(state: &AppState, org: Uuid, worker_id: &str, run: &Run) {
    let Ok(Some(agent)) = crate::control::agents::discovered(&state.pool, org, worker_id, run.agent).await else { return };
    let (kind, outcome) = match run.status {
        RunStatus::Succeeded => ("task_completed", "succeeded"),
        RunStatus::Failed => ("execution_failure", "failed"),
        _ => ("task_completed", "stopped"),
    };
    let error = run.result.as_ref().and_then(|r| r.get("error")).and_then(|e| e.as_str()).map(str::to_string);
    let _ = crate::control::agents::touch(&state.pool, agent.id).await;
    crate::control::activity::record_quietly(
        &state.pool,
        org,
        crate::control::activity::NewEvent {
            agent_id: Some(agent.id),
            run_id: Some(run.id),
            kind,
            tool: "task".into(),
            action: error.unwrap_or_else(|| run.task.lines().next().unwrap_or_default().chars().take(300).collect()),
            context: crate::control::gateway::run_context(run),
            outcome,
            ..Default::default()
        },
    )
    .await;
}

/// The execution gateway for a run's tool call (the worker's `PreToolUse` hook): decide it
/// under the org's policies for the run's agent, record it, and hold it for approval when
/// a policy says so.
async fn check_policy(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Query(q): Query<WorkerQuery>,
    Json(req): Json<crate::control::gateway::CheckRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let auth = worker_is(&state, &auth, &q.worker_id).await?;
    let org = run_org(&state, &auth, id).await?;
    let run = db::get_run(&state.pool, org, id).await?.ok_or_else(not_found)?;
    if run.worker_id.as_deref() != Some(q.worker_id.as_str()) {
        return Err(ApiError(StatusCode::FORBIDDEN, "run belongs to another worker".into()));
    }
    if run.status != RunStatus::Running || run.stop_requested {
        return Err(ApiError(StatusCode::CONFLICT, "the run is not running".into()));
    }
    let agent_id = crate::control::agents::ensure_discovered(&state.pool, org, &q.worker_id, run.agent, &run.model).await?;
    let agent = crate::control::agents::get(&state.pool, org, agent_id).await?.ok_or_else(not_found)?;
    let mut req = req;
    req.timeout_secs = Some(state.config.approval_wait(req.timeout_secs));
    let checked = crate::control::gateway::check(&state.pool, org, &agent, Some((&run, q.worker_id.as_str())), &req)
        .await?
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "tool_name must not be empty".into()))?;
    for ev in checked.events {
        state.events.publish(ev);
    }
    // A held command waits on someone: chat apps hear it as they do for "Ask me".
    if let Ok(a) = serde_json::from_value::<Approval>(checked.body["approval"].clone()) {
        crate::chat_updates::approval_requested(&state, org, &a);
    }
    Ok(Json(checked.body))
}

async fn finish_run(
    State(state): State<AppState>,
    Extension(auth): Extension<WorkerAuth>,
    Path(id): Path<Uuid>,
    Query(q): Query<WorkerQuery>,
    Json(req): Json<FinishRunRequest>,
) -> Result<Json<Run>, ApiError> {
    if !req.status.is_terminal() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "finish status must be terminal".into()));
    }
    let auth = worker_is(&state, &auth, &q.worker_id).await?;
    let org = run_org(&state, &auth, id).await?;
    match db::finish_run(&state.pool, org, id, &q.worker_id, req.status, req.result, req.usage_limit.as_ref(), req.signed_out.as_deref()).await? {
        FinishOutcome::Finished(run, evs) => {
            // Queue any automatic review before publishing the work run's events so the
            // inbox never sees the thread as "Finished, waiting for your reply" in between.
            let after = crate::review::after_finish(&state, org, &run).await;
            for ev in evs {
                state.events.publish(ev);
            }
            if let Some(ev) = after.skip_event {
                state.events.publish(ev);
            }
            if req.usage_limit.is_some() {
                tracing::warn!(run_id = %id, worker = %q.worker_id, agent = %run.agent, "usage limit hit; no other machine can take the run now");
            }
            tracing::info!(run_id = %id, status = run.status.as_str(), "run finished");
            if !after.queued_review {
                crate::chat_updates::run_finished(&state, org, &run);
            }
            run_ended(&state, org, &q.worker_id, &run).await;
            Ok(Json(run))
        }
        FinishOutcome::Requeued(run, evs) => {
            for ev in evs {
                state.events.publish(ev);
            }
            if req.signed_out.is_some() {
                tracing::warn!(run_id = %id, worker = %q.worker_id, agent = %run.agent, "the agent is signed out on this machine; run back in the queue");
                for o in &auth.orgs {
                    state.claims.signal(*o);
                }
                crate::chat_updates::agent_signed_out(&state, org, &run, &q.worker_id);
            } else {
                tracing::warn!(run_id = %id, worker = %q.worker_id, agent = %run.agent, "usage limit hit; run re-queued for another machine");
            }
            Ok(Json(run))
        }
        FinishOutcome::NotFound => Err(not_found()),
        FinishOutcome::NotOwner => Err(ApiError(StatusCode::FORBIDDEN, "run belongs to another worker".into())),
        FinishOutcome::AlreadyFinished(run) => Ok(Json(run)),
    }
}

// ---- sign-in, orgs, tokens ----

/// Public: which ways of signing in this control plane offers.
async fn auth_methods(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({
        "github": state.config.github.is_some(),
        "dev_key": !state.config.dev_key.is_empty(),
        "hosted": state.config.hosted(),
    }))
}

/// The signed-in user (null for the developer key) and the orgs they can act in.
async fn me(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let identity = match auth::identify(&state, &headers).await {
        Ok(Some(i)) => i,
        Ok(None) => return Ok((StatusCode::UNAUTHORIZED, Json(json!({"error": "not signed in"}))).into_response()),
        Err(r) => return Ok(r),
    };
    let (user, orgs, token) = match identity {
        Identity::DevKey => (None, vec![tenancy::default_org(&state.pool).await?], None),
        Identity::User(u) => {
            let orgs = tenancy::memberships(&state.pool, u.id).await?;
            (Some(u), orgs, None)
        }
        // A token sees only its own org, and says what it may do.
        Identity::ApiToken(t) => (t.user, vec![t.org], Some(json!({ "id": t.id, "name": t.name, "scope": t.scope }))),
    };
    let mut v = json!({ "user": user, "orgs": orgs });
    if let Some(t) = token {
        v["token"] = t;
    }
    Ok(Json(v).into_response())
}

/// The org named in a path (id or slug): the caller's current org, or another org they belong to.
async fn path_org(state: &AppState, caller: &Caller, org: &str) -> Result<tenancy::OrgMembership, ApiError> {
    if caller.org.id.to_string() == org || caller.org.slug == org {
        return Ok(caller.org.clone());
    }
    if let Some(u) = &caller.user {
        if let Some(m) = tenancy::memberships(&state.pool, u.id).await?.into_iter().find(|m| m.id.to_string() == org || m.slug == org) {
            return Ok(m);
        }
    }
    Err(ApiError(StatusCode::NOT_FOUND, "org not found".into()))
}

async fn owned_org(state: &AppState, caller: &Caller, org: &str) -> Result<tenancy::OrgMembership, ApiError> {
    let m = path_org(state, caller, org).await?;
    if m.role != "owner" {
        return Err(forbidden("only an owner of this org can do that"));
    }
    Ok(m)
}

#[derive(Deserialize)]
struct NameReq {
    name: String,
}

fn check_name(name: &str, what: &str) -> Result<String, ApiError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 80 {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("{what} must be 1-80 characters")));
    }
    Ok(n.to_string())
}

/// A team org, owned by the caller.
async fn create_org(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(req): Json<NameReq>) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Some(user) = &caller.user else {
        return Err(forbidden("sign in with GitHub to create orgs"));
    };
    let name = check_name(&req.name, "org name")?;
    let id = tenancy::create_org(&state.pool, &name, user.id).await?;
    let org = tenancy::memberships(&state.pool, user.id).await?.into_iter().find(|m| m.id == id);
    Ok((StatusCode::CREATED, Json(json!(org))))
}

/// Rename an org (owners). Its slug stays, so links and saved org choices keep working.
async fn rename_org(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(org): Path<String>, Json(req): Json<NameReq>) -> Result<Json<serde_json::Value>, ApiError> {
    let org = owned_org(&state, &caller, &org).await?;
    let name = check_name(&req.name, "org name")?;
    tenancy::rename_org(&state.pool, org.id, &name).await?;
    tracing::info!(org = %org.id, "org renamed");
    Ok(Json(json!({ "id": org.id, "name": name })))
}

async fn list_members(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(org): Path<String>) -> Result<Json<serde_json::Value>, ApiError> {
    let org = path_org(&state, &caller, &org).await?;
    Ok(Json(json!(tenancy::list_members(&state.pool, org.id).await?)))
}

#[derive(Deserialize)]
struct AddMemberReq {
    login: String,
    #[serde(default)]
    role: Option<String>,
}

/// Add someone who has signed in at least once, by GitHub login. Owners only.
async fn add_member(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(org): Path<String>, Json(req): Json<AddMemberReq>) -> Result<Json<serde_json::Value>, ApiError> {
    let org = owned_org(&state, &caller, &org).await?;
    if org.id == DEFAULT_ORG {
        return Err(forbidden("the default org belongs to whoever holds the developer key"));
    }
    let role = req.role.as_deref().unwrap_or("member");
    if !["owner", "member"].contains(&role) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "role must be owner or member".into()));
    }
    match tenancy::add_member(&state.pool, org.id, req.login.trim(), role).await? {
        tenancy::AddMember::Added(u) => Ok(Json(json!({ "login": u.login, "role": role }))),
        tenancy::AddMember::NoSuchUser => Err(ApiError(StatusCode::NOT_FOUND, "no Sidefleet user with that GitHub login; they need to sign in once first".into())),
    }
}

// ---- API tokens ----

/// The caller's own API tokens in the current org (the page or the developer key; a token
/// can't reach these routes).
async fn list_api_tokens(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!(tenancy::list_api_tokens(&state.pool, caller.org_id(), caller.user_id()).await?)))
}

#[derive(Deserialize)]
struct ApiTokenReq {
    name: String,
    scope: String,
}

/// Mint an API token that acts as the caller in the current org. The value is in this response only.
async fn create_api_token(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(req): Json<ApiTokenReq>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let name = check_name(&req.name, "token name")?;
    let scope = tenancy::Scope::parse(req.scope.trim()).ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "scope must be one of read, tasks, full".into()))?;
    let (token, value) = tenancy::create_api_token(&state.pool, caller.org_id(), caller.user_id(), &name, scope).await?;
    tracing::info!(org = %caller.org_id(), token = %token.id, scope = scope.as_str(), "API token created");
    let mut v = json!(token);
    v["token"] = json!(value);
    Ok((StatusCode::CREATED, Json(v)))
}

async fn revoke_api_token(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<serde_json::Value>, ApiError> {
    let t = tenancy::revoke_api_token(&state.pool, caller.org_id(), caller.user_id(), id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "token not found".into()))?;
    tracing::info!(org = %caller.org_id(), token = %id, "API token revoked");
    Ok(Json(json!(t)))
}

#[derive(Deserialize)]
struct ChatUpdatesReq {
    kind: String,
    url: String,
    #[serde(default)]
    all_tasks: bool,
}

/// Turn on updates in chat for one of the caller's connections. The response carries the
/// secret the app checks updates with (Hermes route secret, OpenClaw hook token).
async fn set_chat_updates(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(req): Json<ChatUpdatesReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let kind = req.kind.trim();
    if !crate::chat_updates::KINDS.contains(&kind) {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("kind must be one of {}", crate::chat_updates::KINDS.join(", "))));
    }
    let url = req.url.trim();
    if url.len() > 2000 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "that address is too long".into()));
    }
    crate::chat_updates::check_url(url, state.config.private_webhooks).await.map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    let (token, secret) = tenancy::set_chat_updates(&state.pool, caller.org_id(), caller.user_id(), id, kind, url, req.all_tasks)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "token not found".into()))?;
    tracing::info!(org = %caller.org_id(), token = %id, kind, "chat updates on");
    let mut v = json!(token);
    v["secret"] = json!(secret);
    Ok(Json(v))
}

async fn clear_chat_updates(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<serde_json::Value>, ApiError> {
    let t = tenancy::clear_chat_updates(&state.pool, caller.org_id(), caller.user_id(), id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "token not found".into()))?;
    Ok(Json(json!(t)))
}

/// Send one test update now and say how it went (`502` with the reason when it didn't arrive).
async fn test_chat_updates(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> Result<Json<serde_json::Value>, ApiError> {
    let target = tenancy::chat_update_target(&state.pool, caller.org_id(), caller.user_id(), id)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "updates aren't on for that connection".into()))?;
    crate::chat_updates::send_test(&state, &target).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn list_tokens(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(org): Path<String>) -> Result<Json<serde_json::Value>, ApiError> {
    let org = owned_org(&state, &caller, &org).await?;
    Ok(Json(json!(tenancy::list_tokens(&state.pool, org.id).await?)))
}

/// Mint a worker token. The value is in this response only.
async fn create_token(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(org): Path<String>,
    Json(req): Json<NameReq>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let org = owned_org(&state, &caller, &org).await?;
    let name = check_name(&req.name, "token name")?;
    let (token, value) = tenancy::create_token(&state.pool, org.id, &name, caller.user_id()).await?;
    tracing::info!(org = %org.id, token = %token.id, "worker token created");
    let mut v = json!(token);
    v["token"] = json!(value);
    Ok((StatusCode::CREATED, Json(v)))
}

async fn revoke_token(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path((org, id)): Path<(String, Uuid)>) -> Result<Json<serde_json::Value>, ApiError> {
    let org = owned_org(&state, &caller, &org).await?;
    let t = tenancy::revoke_token(&state.pool, org.id, id).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "token not found".into()))?;
    tracing::info!(org = %org.id, token = %id, "worker token revoked");
    Ok(Json(json!(t)))
}

// ---- machine enrollment ----

#[derive(Deserialize)]
struct EnrollReq {
    worker_id: String,
    machine_name: String,
    #[serde(default)]
    capabilities: sidefleet_core::Capabilities,
}

/// Public: `sidefleet connect` without a token asks to join. The response holds
/// a code to show the person, and a secret only the waiting connect knows.
async fn enroll(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<EnrollReq>) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let worker_id = req.worker_id.trim();
    let name = req.machine_name.trim();
    if worker_id.is_empty() || worker_id.len() > 128 || name.is_empty() || name.len() > 128 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "worker_id and machine_name must be 1-128 characters".into()));
    }
    // Self-hosted: there is one org, so the request waits on its Machines page.
    // Hosted: whoever approves it with the code chooses the org.
    let org = if state.config.hosted() { None } else { Some(DEFAULT_ORG) };
    match tenancy::create_enrollment(&state.pool, org, name, worker_id, &req.capabilities).await? {
        NewEnrollment::Created(e, secret) => {
            tracing::info!(enrollment = %e.id, machine = %e.machine_name, "machine asked to join");
            let base = public_base(&state, &headers);
            Ok((
                StatusCode::CREATED,
                Json(json!({
                    "id": e.id,
                    "code": e.code,
                    "secret": secret,
                    "expires_at": e.expires_at,
                    "approve_url": format!("{base}/#/machines?code={}", e.code),
                    "poll_interval_secs": 2,
                })),
            ))
        }
        NewEnrollment::TooMany => Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "too many machines are waiting for approval; try again in a few minutes".into())),
    }
}

/// Public, authenticated by the enrollment secret: pending (202), approved with
/// the token (200, once), denied (403), expired or already collected (410).
async fn enroll_poll(State(state): State<AppState>, Path(id): Path<Uuid>, headers: HeaderMap) -> Result<Response, ApiError> {
    let secret = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    Ok(match tenancy::poll_enrollment(&state.pool, id, secret).await? {
        Poll::Pending(e) => (StatusCode::ACCEPTED, Json(json!({"status": "pending", "code": e.code, "expires_at": e.expires_at}))).into_response(),
        Poll::Approved { token, org } => {
            tracing::info!(enrollment = %id, org = %org.id, "machine approved; token collected");
            Json(json!({"status": "approved", "token": token, "org": {"id": org.id, "name": org.name, "slug": org.slug}})).into_response()
        }
        Poll::Denied => (StatusCode::FORBIDDEN, Json(json!({"status": "denied", "error": "the request to join was denied"}))).into_response(),
        Poll::Expired => (StatusCode::GONE, Json(json!({"status": "expired", "error": "the request expired before anyone approved it"}))).into_response(),
        Poll::Collected => (StatusCode::GONE, Json(json!({"status": "collected", "error": "the token for this request was already handed out"}))).into_response(),
        Poll::NotFound => return Err(ApiError(StatusCode::NOT_FOUND, "unknown enrollment".into())),
    })
}

async fn list_enrollments(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!(tenancy::pending_enrollments(&state.pool, caller.org_id()).await?)))
}

#[derive(Deserialize)]
struct CodeReq {
    #[serde(default)]
    code: Option<String>,
}

/// Find a waiting machine by the code its terminal shows.
async fn lookup_enrollment(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(req): Json<CodeReq>) -> Result<Json<serde_json::Value>, ApiError> {
    let code = req.code.unwrap_or_default();
    let e = tenancy::enrollment_by_code(&state.pool, caller.org_id(), &code).await?;
    e.map(|e| Json(json!(e))).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no machine is waiting with that code (it may have expired)".into()))
}

async fn approve_enrollment(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(req): Json<CodeReq>) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(l) = caller.org.limits {
        if db::count_workers(&state.pool, caller.org_id()).await? >= l.machines {
            return Err(over_limit(&caller.org.plan, format!("{} allowed", match l.machines { 1 => "1 machine is".to_string(), n => format!("{n} machines are") })));
        }
    }
    decide(&state, &caller, id, req.code.as_deref(), true).await
}

async fn deny_enrollment(State(state): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>, Json(req): Json<CodeReq>) -> Result<Json<serde_json::Value>, ApiError> {
    decide(&state, &caller, id, req.code.as_deref(), false).await
}

async fn decide(state: &AppState, caller: &Caller, id: Uuid, code: Option<&str>, approve: bool) -> Result<Json<serde_json::Value>, ApiError> {
    match tenancy::decide_enrollment(&state.pool, caller.org_id(), caller.user_id(), id, code, approve).await? {
        Decide::Done(e) => {
            tracing::info!(enrollment = %id, org = %caller.org_id(), approved = approve, machine = %e.machine_name, "enrollment decided");
            Ok(Json(json!(e)))
        }
        Decide::NotFound => Err(ApiError(StatusCode::NOT_FOUND, "no machine is waiting with that id and code".into())),
        Decide::Expired => Err(ApiError(StatusCode::GONE, "the request expired; run `sidefleet connect` again on that machine".into())),
        Decide::AlreadyDecided(s) => Err(ApiError(StatusCode::CONFLICT, format!("this request was already {s}"))),
    }
}
