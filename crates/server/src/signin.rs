//! One-time sign-in links for `sidefleet up` and `sidefleet open`: the command, holding the
//! developer key, asks for a random token; the browser opens `/#/signin/<token>` (the
//! fragment never reaches the server or its logs) and the page swaps the token for the
//! developer key once, within a minute. Only the token's SHA-256 is stored, and tokens are
//! never logged.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use crate::auth::{identify, sha256_hex, Identity};
use crate::AppState;

/// How long a link works.
pub const LINK_SECS: i64 = 60;

pub fn router() -> Router<AppState> {
    Router::new().route("/v1/auth/links", post(create)).route("/v1/auth/links/redeem", post(redeem))
}

fn err(status: StatusCode, msg: &str) -> Response {
    crate::request_log::error_response(status, msg)
}

/// A new link token, good for one swap within [`LINK_SECS`].
pub async fn issue(pool: &PgPool) -> sqlx::Result<(String, DateTime<Utc>)> {
    let token = crate::tenancy::random_hex(24);
    let expires: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO sign_in_links (token_hash, expires_at) VALUES ($1, now() + make_interval(secs => $2)) RETURNING expires_at",
    )
    .bind(sha256_hex(&token))
    .bind(LINK_SECS as f64)
    .fetch_one(pool)
    .await?;
    // Old links are no use to anyone.
    sqlx::query("DELETE FROM sign_in_links WHERE expires_at < now() - interval '1 day'").execute(pool).await?;
    Ok((token, expires))
}

/// Use up `token`: true the first time, within its minute.
pub async fn take(pool: &PgPool, token: &str) -> sqlx::Result<bool> {
    let n = sqlx::query("UPDATE sign_in_links SET used_at = now() WHERE token_hash = $1 AND used_at IS NULL AND expires_at > now()")
        .bind(sha256_hex(token))
        .execute(pool)
        .await?
        .rows_affected();
    Ok(n == 1)
}

/// Developer key only: a session or an API token can't mint a key-bearing link.
async fn create(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match identify(&state, &headers).await {
        Ok(Some(Identity::DevKey)) => {}
        Ok(_) => return err(StatusCode::FORBIDDEN, "sign-in links need the developer key"),
        Err(r) => return r,
    }
    match issue(&state.pool).await {
        Ok((token, expires_at)) => {
            let path = format!("/#/signin/{token}");
            (StatusCode::CREATED, Json(json!({"token": token, "path": path, "expires_at": expires_at}))).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "creating a sign-in link failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}

#[derive(Deserialize)]
struct Redeem {
    token: String,
}

async fn redeem(State(state): State<AppState>, Json(body): Json<Redeem>) -> Response {
    let key = state.config.dev_key.clone();
    if key.is_empty() || body.token.len() > 200 {
        return err(StatusCode::UNAUTHORIZED, "this sign-in link doesn't work; run `sidefleet open` for a new one");
    }
    match take(&state.pool, body.token.trim()).await {
        Ok(true) => Json(json!({"key": key})).into_response(),
        Ok(false) => err(StatusCode::UNAUTHORIZED, "this sign-in link was used or has expired; run `sidefleet open` for a new one"),
        Err(e) => {
            tracing::error!(error = %e, "redeeming a sign-in link failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "database error")
        }
    }
}
