//! Paying for Pro with Stripe: a Checkout session to subscribe, the customer portal to manage or
//! cancel, and a signed webhook that sets `orgs.plan`. Off unless `SIDEFLEET_STRIPE_SECRET_KEY`,
//! `SIDEFLEET_STRIPE_WEBHOOK_SECRET` and `SIDEFLEET_STRIPE_PRICE_PRO` are set (hosted mode only).
//! Talks to Stripe's REST API directly; there is no SDK.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::auth::Caller;
use crate::chat_updates::{hex, hmac_sha256};
use crate::tenancy::DEFAULT_ORG;
use crate::AppState;

/// How far a webhook's signed timestamp may be from our clock, either way.
pub const SIGNATURE_TOLERANCE_SECS: u64 = 300;

/// A Stripe account: the API key, the webhook endpoint's signing secret and the Pro price. The API
/// URL is configurable so tests can stand in for Stripe. Deliberately not `Debug`: it holds secrets.
#[derive(Clone)]
pub struct Stripe {
    pub secret_key: String,
    pub webhook_secret: String,
    pub price_pro: String,
    pub api_url: String,
}

impl Stripe {
    pub fn new(secret_key: String, webhook_secret: String, price_pro: String) -> Self {
        Self { secret_key, webhook_secret, price_pro, api_url: "https://api.stripe.com".into() }
    }
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "database error");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "database error".into())
    }
}

/// Behind the developer auth layer.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/billing", get(get_billing))
        .route("/v1/billing/checkout", post(checkout))
        .route("/v1/billing/portal", post(portal))
}

/// No auth: Stripe calls it, and the signature is the check.
pub fn public_router() -> Router<AppState> {
    // Stripe's events about one subscription are a few KB; anyone can POST here, so keep it small.
    Router::new().route("/v1/billing/webhook", post(webhook).layer(DefaultBodyLimit::max(MAX_WEBHOOK_BYTES)))
}

/// The largest webhook body read.
pub const MAX_WEBHOOK_BYTES: usize = 256 * 1024;

/// Stripe and the public address, when billing is on. `Config::from_env` refuses Stripe without
/// `SIDEFLEET_PUBLIC_URL`, so the return URLs never come from a request's Host header.
fn configured(state: &AppState) -> Option<(&Stripe, &str)> {
    Some((state.config.stripe.as_ref()?, state.config.public_url.as_deref()?))
}

/// Billing applies to this org: Stripe is set up and it isn't the self-hosting default org.
fn enabled_for(state: &AppState, org: Uuid) -> Option<(&Stripe, &str)> {
    configured(state).filter(|_| org != DEFAULT_ORG)
}

fn not_enabled() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "billing is not set up on this control plane".into())
}

fn owners_only(caller: &Caller) -> Result<(), ApiError> {
    if caller.is_owner() {
        Ok(())
    } else {
        Err(ApiError(StatusCode::FORBIDDEN, "only an owner of this org can manage its billing".into()))
    }
}

struct OrgBilling {
    plan: String,
    customer: Option<String>,
    subscription: Option<String>,
}

async fn org_billing(state: &AppState, org: Uuid) -> Result<OrgBilling, ApiError> {
    let r = sqlx::query("SELECT plan, stripe_customer_id, stripe_subscription_id FROM orgs WHERE id = $1")
        .bind(org)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "org not found".into()))?;
    Ok(OrgBilling { plan: r.get("plan"), customer: r.get("stripe_customer_id"), subscription: r.get("stripe_subscription_id") })
}

/// `{enabled, plan, managed}` for the caller's org; any member may ask.
async fn get_billing(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<Value>, ApiError> {
    let b = org_billing(&state, caller.org_id()).await?;
    let enabled = enabled_for(&state, caller.org_id()).is_some();
    Ok(Json(json!({ "enabled": enabled, "plan": b.plan, "managed": b.customer.is_some() })))
}

#[derive(Deserialize)]
struct CheckoutReq {
    plan: String,
}

/// A Stripe Checkout session for Pro; the page sends the browser to its `url`.
async fn checkout(State(state): State<AppState>, Extension(caller): Extension<Caller>, Json(req): Json<CheckoutReq>) -> Result<Json<Value>, ApiError> {
    let (stripe, base) = enabled_for(&state, caller.org_id()).ok_or_else(not_enabled)?;
    owners_only(&caller)?;
    if req.plan != "pro" {
        return Err(ApiError(StatusCode::BAD_REQUEST, "plan must be \"pro\"".into()));
    }
    let org = caller.org_id();
    let b = org_billing(&state, org).await?;
    if b.plan != "free" {
        return Err(ApiError(StatusCode::CONFLICT, format!("this org is already on the {} plan", b.plan)));
    }
    if b.subscription.is_some() {
        return Err(ApiError(StatusCode::CONFLICT, "this org already has a subscription; open Manage billing to pay or change it".into()));
    }
    let org_s = org.to_string();
    let mut form: Vec<(&str, String)> = vec![
        ("mode", "subscription".into()),
        ("line_items[0][price]", stripe.price_pro.clone()),
        ("line_items[0][quantity]", "1".into()),
        ("client_reference_id", org_s.clone()),
        ("metadata[org_id]", org_s.clone()),
        ("subscription_data[metadata][org_id]", org_s),
        ("success_url", format!("{base}/#/machines?billing=done")),
        ("cancel_url", format!("{base}/#/machines")),
    ];
    match (&b.customer, caller.user.as_ref().and_then(|u| u.email.as_deref())) {
        (Some(c), _) => form.push(("customer", c.clone())),
        (None, Some(email)) => form.push(("customer_email", email.to_string())),
        (None, None) => {}
    }
    let url = create_session(stripe, "/v1/checkout/sessions", &form, "checkout").await?;
    tracing::info!(org = %org, "stripe checkout session created");
    Ok(Json(json!({ "url": url })))
}

/// A Stripe customer portal session, to change the card, see invoices or cancel.
async fn portal(State(state): State<AppState>, Extension(caller): Extension<Caller>) -> Result<Json<Value>, ApiError> {
    let (stripe, base) = enabled_for(&state, caller.org_id()).ok_or_else(not_enabled)?;
    owners_only(&caller)?;
    let b = org_billing(&state, caller.org_id()).await?;
    let Some(customer) = b.customer else {
        return Err(ApiError(StatusCode::CONFLICT, "this org has no billing account yet".into()));
    };
    let form = [("customer", customer), ("return_url", format!("{base}/#/machines"))];
    let url = create_session(stripe, "/v1/billing_portal/sessions", &form, "portal").await?;
    Ok(Json(json!({ "url": url })))
}

/// POST a form to Stripe and return the `url` of the session it made.
async fn create_session(stripe: &Stripe, path: &str, form: &[(&str, String)], what: &str) -> Result<String, ApiError> {
    let failed = || ApiError(StatusCode::BAD_GATEWAY, "Stripe did not answer as expected; try again in a minute".into());
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| failed())?;
    let r = http
        .post(format!("{}{path}", stripe.api_url.trim_end_matches('/')))
        .bearer_auth(&stripe.secret_key)
        .form(form)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, session = what, "stripe request failed");
            failed()
        })?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        // Stripe's own message can quote what was sent (an email address): log only its kind.
        let err = &body["error"];
        tracing::warn!(%status, kind = err["type"].as_str().unwrap_or(""), code = err["code"].as_str().unwrap_or(""), session = what, "stripe refused the session");
        return Err(failed());
    }
    match body["url"].as_str() {
        // The browser is sent there: only ever an https page.
        Some(u) if u.starts_with("https://") => Ok(u.to_string()),
        _ => {
            tracing::warn!(session = what, "stripe session had no url");
            Err(failed())
        }
    }
}

// ---- webhook ----

/// Check a `Stripe-Signature` header (`t=<unix time>,v1=<hex>[,v1=…]`) against the raw body: some
/// `v1` must be the HMAC-SHA256 of `<t>.<body>` under the endpoint's secret, compared in constant
/// time, and `t` must be within [`SIGNATURE_TOLERANCE_SECS`] of `now`.
pub fn verify_signature(secret: &str, header: &str, body: &[u8], now: i64) -> Result<(), &'static str> {
    let mut t: Option<&str> = None;
    let mut sigs: Vec<&str> = Vec::new();
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => t = Some(v),
            Some(("v1", v)) => sigs.push(v),
            _ => {}
        }
    }
    let t = t.ok_or("no timestamp in the signature")?;
    let ts: i64 = t.parse().map_err(|_| "bad timestamp in the signature")?;
    if sigs.is_empty() {
        return Err("no v1 signature");
    }
    if now.abs_diff(ts) > SIGNATURE_TOLERANCE_SECS {
        return Err("signature timestamp is too far from now");
    }
    let mut signed = Vec::with_capacity(t.len() + 1 + body.len());
    signed.extend_from_slice(t.as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(body);
    let expected = hex(&hmac_sha256(secret.as_bytes(), &signed));
    // Look at every candidate, so the time taken doesn't say which one matched.
    let ok = sigs.iter().fold(subtle::Choice::from(0), |acc, s| acc | expected.as_bytes().ct_eq(s.as_bytes()));
    if bool::from(ok) {
        Ok(())
    } else {
        Err("signature does not match")
    }
}

fn bad_request(msg: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

/// Stripe's events: checkout finished, a subscription changed or ended. Answers 200 for anything
/// signed (handled, a repeat or ignored), 400 for anything not, 404 when billing is off.
async fn webhook(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>, ApiError> {
    let Some((stripe, _)) = configured(&state) else {
        return Err(not_enabled());
    };
    let header = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).ok_or_else(|| bad_request("missing Stripe-Signature header"))?;
    if let Err(why) = verify_signature(&stripe.webhook_secret, header, &body, chrono::Utc::now().timestamp()) {
        tracing::warn!(reason = why, "stripe webhook refused");
        return Err(bad_request("bad signature"));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|_| bad_request("body is not JSON"))?;
    let (Some(id), Some(kind)) = (event["id"].as_str(), event["type"].as_str()) else {
        return Err(bad_request("not a Stripe event"));
    };
    let obj = &event["data"]["object"];

    // Recording the event and acting on it commit together: if acting fails, Stripe's retry finds
    // it unrecorded and tries again. A concurrent repeat waits on the insert, then sees it.
    let mut tx = state.pool.begin().await?;
    let fresh = sqlx::query("INSERT INTO billing_events (id, type) VALUES ($1, $2) ON CONFLICT (id) DO NOTHING")
        .bind(id)
        .bind(kind)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        == 1;
    if !fresh {
        tracing::info!(event = kind, "stripe webhook repeated; already handled");
        return Ok(Json(json!({ "ok": true })));
    }
    let org = apply(&mut tx, kind, obj).await?;
    tx.commit().await?;
    match org {
        Some(org) => tracing::info!(org = %org, event = kind, "stripe webhook applied"),
        None => tracing::info!(event = kind, "stripe webhook changed nothing"),
    }
    Ok(Json(json!({ "ok": true })))
}

/// What a subscription's status means for the plan.
enum Standing {
    Paid,
    Lapsed,
    Other,
}

fn standing(status: &str) -> Standing {
    match status {
        "active" | "trialing" | "past_due" => Standing::Paid,
        "canceled" | "unpaid" | "incomplete_expired" | "paused" => Standing::Lapsed,
        _ => Standing::Other,
    }
}

/// Act on one event; returns the org it changed. A plan an operator set by hand (`plan_source =
/// 'operator'`, anything but free) is never touched: Stripe only ever lowers a plan it raised.
async fn apply(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, kind: &str, obj: &Value) -> Result<Option<Uuid>, ApiError> {
    const OPERATOR_PAID: &str = "plan_source = 'operator' AND plan <> 'free'";
    let s = |k: &str| obj[k].as_str().filter(|v| !v.is_empty());
    let changed = match kind {
        "checkout.session.completed" => {
            let Some(org) = s("client_reference_id").and_then(|v| Uuid::parse_str(v).ok()).filter(|o| *o != DEFAULT_ORG) else {
                return Ok(None);
            };
            // Only sessions this control plane made: a Payment Link on the same Stripe account
            // takes `client_reference_id` from its URL, but not our metadata or a subscription.
            if s("mode") != Some("subscription") || obj["metadata"]["org_id"].as_str() != Some(org.to_string().as_str()) {
                return Ok(None);
            }
            let (Some(customer), Some(subscription)) = (s("customer"), s("subscription")) else {
                return Ok(None);
            };
            // A payment that settles later (`unpaid` here) keeps the ids; the subscription's own
            // `active` update raises the plan once it clears.
            let paid = obj["payment_status"].as_str() != Some("unpaid");
            // Never take over another customer or a different live subscription: a second
            // checkout paid in another tab leaves the first in place, and says so in the log.
            let r = sqlx::query(&format!(
                "UPDATE orgs SET stripe_customer_id = $2, stripe_subscription_id = $3,
                    plan = CASE WHEN {OPERATOR_PAID} OR NOT $4 THEN plan ELSE 'pro' END,
                    plan_source = CASE WHEN {OPERATOR_PAID} OR NOT $4 THEN plan_source ELSE 'stripe' END
                 WHERE id = $1 AND (stripe_customer_id IS NULL OR stripe_customer_id = $2)
                   AND (stripe_subscription_id IS NULL OR stripe_subscription_id = $3)
                 RETURNING id"
            ))
            .bind(org)
            .bind(customer)
            .bind(subscription)
            .bind(paid)
            .fetch_optional(&mut **tx)
            .await?;
            if r.is_none() {
                tracing::warn!(org = %org, subscription, "stripe checkout completed for an org that already has another customer or subscription; look for a duplicate subscription in Stripe");
            }
            r
        }
        "customer.subscription.updated" => {
            let (Some(customer), Some(sub)) = (s("customer"), s("id")) else { return Ok(None) };
            // Only the subscription the org has now: a late event about an older one changes nothing.
            let sql = match standing(obj["status"].as_str().unwrap_or("")) {
                Standing::Paid => format!(
                    "UPDATE orgs SET plan = 'pro', plan_source = 'stripe'
                     WHERE stripe_customer_id = $1 AND stripe_subscription_id = $2 AND NOT ({OPERATOR_PAID}) RETURNING id"
                ),
                Standing::Lapsed => "UPDATE orgs SET plan = 'free'
                     WHERE stripe_customer_id = $1 AND stripe_subscription_id = $2 AND plan_source = 'stripe' RETURNING id"
                    .to_string(),
                Standing::Other => return Ok(None),
            };
            sqlx::query(&sql).bind(customer).bind(sub).fetch_optional(&mut **tx).await?
        }
        "customer.subscription.deleted" => {
            let (Some(customer), Some(sub)) = (s("customer"), s("id")) else { return Ok(None) };
            sqlx::query(
                "UPDATE orgs SET plan = CASE WHEN plan_source = 'stripe' THEN 'free' ELSE plan END, stripe_subscription_id = NULL
                 WHERE stripe_customer_id = $1 AND stripe_subscription_id = $2 RETURNING id",
            )
            .bind(customer)
            .bind(sub)
            .fetch_optional(&mut **tx)
            .await?
        }
        _ => return Ok(None),
    };
    Ok(changed.map(|r| r.get("id")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "whsec_test_0000";

    fn header_for(t: i64, body: &[u8]) -> String {
        let mut signed = format!("{t}.").into_bytes();
        signed.extend_from_slice(body);
        format!("t={t},v1={}", hex(&hmac_sha256(SECRET.as_bytes(), &signed)))
    }

    #[test]
    fn hmac_matches_a_known_vector() {
        // RFC 4231, test case 2.
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn signature_checks() {
        let body = br#"{"id":"evt_1","type":"checkout.session.completed"}"#;
        let now = 1_800_000_000;
        // Computed independently: printf '%s' '1800000000.{"id":"evt_1","type":"checkout.session.completed"}' | openssl dgst -sha256 -hmac whsec_test_0000
        let good = "t=1800000000,v1=000c45d078a387456b135aea9ca5c86df9d01e7aa9483bc29e5199020fad616f";
        let ours = header_for(now, body);
        assert_eq!(verify_signature(SECRET, &ours, body, now), Ok(()));
        assert_eq!(ours, good, "the vector above was worked out with openssl");
        // Stripe adds a second v1 while a secret is being rolled; either may match.
        let two = format!("t={now},v1={},{}", "0".repeat(64), ours.split_once(',').unwrap().1);
        assert_eq!(verify_signature(SECRET, &two, body, now), Ok(()));
        assert!(verify_signature("whsec_other", &ours, body, now).is_err());
        assert!(verify_signature(SECRET, &ours, br#"{"id":"evt_2"}"#, now).is_err());
        assert!(verify_signature(SECRET, &ours, body, now + 301).is_err());
        assert!(verify_signature(SECRET, &ours, body, now - 301).is_err());
        assert_eq!(verify_signature(SECRET, &ours, body, now + 300), Ok(()));
        assert!(verify_signature(SECRET, &format!("t={now}"), body, now).is_err());
        assert!(verify_signature(SECRET, &format!("t={now},v0={}", &ours[ours.len() - 64..]), body, now).is_err());
        assert!(verify_signature(SECRET, &ours.replace("t=", "t=x"), body, now).is_err());
        assert!(verify_signature(SECRET, "", body, now).is_err());
        // An absurd timestamp is refused, not an overflow.
        assert!(verify_signature(SECRET, &format!("t={},v1=00", i64::MIN), body, i64::MAX).is_err());
    }
}
