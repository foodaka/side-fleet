//! Briefs backlog: validation, duplicate guard and `GET /v1/briefs`.
//!
//! A root run created from a brief file carries `brief: {path, title, sha256}` in JSONB.
//! `GET /v1/briefs` returns the latest root run per `(repo, brief.path)` in the caller's org.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sidefleet_core::{Agent, BriefRef, RunStatus};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::auth::Caller;
use crate::AppState;

const MAX_PATH_BYTES: usize = 300;
const MAX_TITLE_CHARS: usize = 300;
const MAX_LIST: i64 = 500;

/// SQL expression for a brief thread's state (referring to root row `r`):
/// if any run in the thread is active (`running` before `queued`), use that state;
/// otherwise use the latest `kind = 'agent'` run (fallback `r.status`).
/// Auxiliary runs (`pr`, `merge`, `integrate`, `handoff`, `restore`) therefore do not
/// mask a finished agent run or flip a failed agent run to succeeded.
const BRIEF_STATE_SQL: &str = "COALESCE(
    (SELECT l.status FROM runs l
      WHERE (l.id = r.id OR l.parent_id = r.id) AND l.status IN ('queued', 'running')
      ORDER BY (l.status = 'running') DESC, l.created_at DESC LIMIT 1),
    (SELECT l.status FROM runs l
      WHERE (l.id = r.id OR l.parent_id = r.id) AND l.kind = 'agent'
      ORDER BY l.created_at DESC LIMIT 1),
    r.status
)";

/// Pull request summary attached to a brief row when the thread has a PR.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefPr {
    pub url: String,
    pub state: String,
}

/// One row of `GET /v1/briefs`: the latest root run for `(repo, path)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefItem {
    pub repo: String,
    pub path: String,
    pub title: String,
    pub sha256: String,
    pub run_id: Uuid,
    pub state: RunStatus,
    pub agent: Agent,
    pub model: String,
    pub worker_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub pr: Option<BriefPr>,
}

#[derive(Deserialize)]
struct ListBriefsQuery {
    repo: Option<String>,
}

struct ApiError(StatusCode, String);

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

pub fn router() -> Router<AppState> {
    Router::new().route("/v1/briefs", get(list_briefs))
}

/// Validate a `BriefRef` from `POST /v1/runs` and return the normalized JSONB value to store.
/// Path must be strictly `briefs/<name>.md` (no subfolders, no `..`, no control chars).
pub fn validate(brief: &BriefRef) -> Result<Value, String> {
    let path = brief.path.trim();
    let valid_path = path.len() <= MAX_PATH_BYTES
        && path
            .strip_prefix("briefs/")
            .and_then(|rest| rest.strip_suffix(".md"))
            .is_some_and(|stem| {
                !stem.is_empty()
                    && !stem.contains('/')
                    && !stem.contains('\\')
                    && !stem.contains("..")
                    && stem != "."
                    && !stem.chars().any(char::is_control)
            });
    if !valid_path {
        return Err(format!(
            "brief.path must be briefs/<name>.md, with no subfolders or .., at most {MAX_PATH_BYTES} bytes"
        ));
    }

    let title = brief.title.trim();
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("brief.title can be at most {MAX_TITLE_CHARS} characters"));
    }

    let sha = brief.sha256.trim();
    if !sha.is_empty() && (sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("brief.sha256 must be 64 hex characters or empty".into());
    }

    Ok(json!({
        "path": path,
        "title": title,
        "sha256": sha.to_ascii_lowercase(),
    }))
}

/// Serialise brief queuing for `(org, repo, path)` within `tx` and check whether an
/// existing brief run blocks a new one.
/// Returns `Some((existing_run_id, message))` when a 409 should be returned:
/// - Another root run in the org has the same `repo` and `brief.path` and its state
///   is queued or running (always blocked, even when `again` is true).
/// - Its latest root run's state is succeeded and `again` is false.
///
/// Archived threads are included so re-queuing finished work stays guarded.
pub async fn lock_and_find_conflict(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    repo: &str,
    path: &str,
    again: bool,
) -> sqlx::Result<Option<(Uuid, &'static str)>> {
    let lock_key = format!("brief:{org}:{repo}:{path}");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 1))")
        .bind(&lock_key)
        .execute(&mut **tx)
        .await?;

    let rows = sqlx::query(&format!(
        "SELECT r.id, {BRIEF_STATE_SQL} AS brief_state
           FROM runs r
          WHERE r.org_id = $1
            AND r.parent_id IS NULL
            AND r.repo = $2
            AND r.brief IS NOT NULL
            AND r.brief->>'path' = $3
          ORDER BY r.created_at DESC, r.id DESC"
    ))
    .bind(org)
    .bind(repo)
    .bind(path)
    .fetch_all(&mut **tx)
    .await?;

    for r in &rows {
        let status: &str = r.get("brief_state");
        if status == "queued" || status == "running" {
            return Ok(Some((r.get("id"), "this brief is already queued")));
        }
    }

    if again {
        return Ok(None);
    }

    if let Some(latest) = rows.first() {
        let status: &str = latest.get("brief_state");
        if status == "succeeded" {
            return Ok(Some((latest.get("id"), "this brief already succeeded")));
        }
    }

    Ok(None)
}

/// Latest root run per `(repo, brief.path)` in the caller's org, newest first, up to 500.
/// Archived threads that are no longer active are left out.
async fn list_briefs(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<ListBriefsQuery>,
) -> Result<Json<Vec<BriefItem>>, ApiError> {
    let repo = q
        .repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let rows = sqlx::query(&format!(
        "WITH latest_roots AS (
             SELECT DISTINCT ON (r.repo, r.brief->>'path')
                    r.id, r.repo, r.brief, r.agent, r.model, r.status,
                    r.created_at, r.finished_at, r.pr, r.archived_at
               FROM runs r
              WHERE r.org_id = $1
                AND r.parent_id IS NULL
                AND r.brief IS NOT NULL
                AND ($2::text IS NULL OR r.repo = $2)
              ORDER BY r.repo, r.brief->>'path', r.created_at DESC, r.id DESC
         ),
         visible AS (
             SELECT r.*
               FROM latest_roots r
              WHERE r.archived_at IS NULL
                 OR EXISTS (
                     SELECT 1 FROM runs l
                      WHERE (l.id = r.id OR l.parent_id = r.id)
                        AND l.status IN ('queued', 'running')
                 )
              ORDER BY r.created_at DESC, r.id DESC
              LIMIT $3
         )
         SELECT r.repo,
                COALESCE(r.brief->>'path', '') AS path,
                COALESCE(r.brief->>'title', '') AS title,
                COALESCE(r.brief->>'sha256', '') AS sha256,
                r.id AS run_id,
                {BRIEF_STATE_SQL} AS state,
                COALESCE(latest.agent, r.agent) AS agent,
                COALESCE(latest.model, r.model) AS model,
                (SELECT l.worker_id FROM runs l
                  WHERE (l.id = r.id OR l.parent_id = r.id) AND l.worker_id IS NOT NULL
                  ORDER BY l.created_at DESC LIMIT 1) AS worker_id,
                r.created_at,
                CASE WHEN EXISTS (
                    SELECT 1 FROM runs l
                     WHERE (l.id = r.id OR l.parent_id = r.id) AND l.status IN ('queued', 'running')
                ) THEN NULL
                ELSE COALESCE(
                    (SELECT l.finished_at FROM runs l
                      WHERE (l.id = r.id OR l.parent_id = r.id) AND l.kind = 'agent'
                      ORDER BY l.created_at DESC LIMIT 1),
                    r.finished_at
                ) END AS finished_at,
                r.pr
           FROM visible r
           LEFT JOIN LATERAL (
               SELECT l.agent, l.model FROM runs l
                WHERE (l.id = r.id OR l.parent_id = r.id) AND l.kind = 'agent'
                ORDER BY (l.status = 'running') DESC, l.created_at DESC LIMIT 1
           ) latest ON true
          ORDER BY r.created_at DESC, r.id DESC"
    ))
    .bind(caller.org_id())
    .bind(repo)
    .bind(MAX_LIST)
    .fetch_all(&state.pool)
    .await?;

    let items = rows
        .iter()
        .map(|r| {
            let state_str: String = r.get("state");
            let pr = r.get::<Option<Value>, _>("pr").and_then(|v| {
                Some(BriefPr {
                    url: v.get("url")?.as_str()?.to_string(),
                    state: v.get("state")?.as_str()?.to_string(),
                })
            });
            BriefItem {
                repo: r.get("repo"),
                path: r.get("path"),
                title: r.get("title"),
                sha256: r.get("sha256"),
                run_id: r.get("run_id"),
                state: RunStatus::parse(&state_str).unwrap_or(RunStatus::Failed),
                agent: Agent::parse(r.get::<&str, _>("agent")).unwrap_or(Agent::Claude),
                model: r.get("model"),
                worker_id: r.get("worker_id"),
                created_at: r.get("created_at"),
                finished_at: r.get("finished_at"),
                pr,
            }
        })
        .collect();

    Ok(Json(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(path: &str, title: &str, sha256: &str) -> BriefRef {
        BriefRef {
            path: path.into(),
            title: title.into(),
            sha256: sha256.into(),
        }
    }

    #[test]
    fn validates_brief_ref() {
        let hex64 = "a".repeat(64);
        let ok = validate(&mk("briefs/2026-12-07-fix-login.md", "Fix login", &hex64)).unwrap();
        assert_eq!(ok["path"], "briefs/2026-12-07-fix-login.md");
        assert_eq!(ok["title"], "Fix login");
        assert_eq!(ok["sha256"], hex64);

        // Empty sha256 is allowed, and uppercase hex is normalised to lowercase.
        assert!(validate(&mk("briefs/a.md", "A", "")).is_ok());
        assert!(validate(&mk("briefs/v1.2.md", "A", "")).is_ok());
        let upper = validate(&mk("briefs/a.md", "A", &"A".repeat(64))).unwrap();
        assert_eq!(upper["sha256"], "a".repeat(64));

        // Bad paths: absolute, traversal, wrong prefix/ext, nested folders, empty/dot stem, slashes.
        for bad in [
            "/briefs/a.md",
            "briefs/../a.md",
            "docs/a.md",
            "briefs/a.txt",
            "briefs/a.MD",
            "briefs/.md",
            "briefs/..md",
            "briefs/...md",
            "briefs//a.md",
            "briefs/./a.md",
            "briefs/done/a.md",
            "briefs/sub/a.md",
            "briefs/a\\b.md",
            "briefs/a\nb.md",
            &format!("briefs/{}.md", "a".repeat(300)),
        ] {
            assert!(validate(&mk(bad, "T", "")).is_err(), "{bad}");
        }

        // Bad title and sha256.
        assert!(validate(&mk("briefs/a.md", &"x".repeat(301), "")).is_err());
        assert!(validate(&mk("briefs/a.md", "T", "abc")).is_err());
        assert!(validate(&mk("briefs/a.md", "T", &"z".repeat(64))).is_err());
    }
}
