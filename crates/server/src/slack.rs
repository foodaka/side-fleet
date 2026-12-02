//! Slack as a kind of updates in chat. A held command arrives in a channel, through the
//! incoming webhook of a Slack app the user made in their own workspace, with Approve and
//! Deny buttons. Pressing one decides it.
//!
//! Slack sends the press to `POST /v1/slack/actions`, signed with the app's signing secret,
//! which the connection keeps as its `notify_secret`. The press decides as that connection:
//! the same org, user and scope as its API token, through the same `decide_tool` the approve
//! endpoint uses. So anyone who can press the button in the channel acts as the person who
//! made the connection, and nothing more.
//!
//! Slack hears approval requests, what became of them, and the test. The other updates are
//! written for an assistant to act on, not for people, so Slack doesn't get them.

use std::sync::RwLock;
use std::time::Duration;

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sidefleet_core::{Approval, ApprovalStatus};
use sqlx::{PgPool, Row};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::auth::{self, Caller};
use crate::chat_updates::{self, hex, hmac_sha256};
use crate::tenancy::{self, OrgMembership, Scope, User, DEFAULT_ORG};
use crate::AppState;

/// The largest button press taken. Slack's are a few KB.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// How far a press's timestamp may be from now, either way, in seconds.
const MAX_SKEW_SECS: u64 = 300;
const SLACK_HOOKS: &str = "https://hooks.slack.com";

pub const TEST_TEXT: &str = "Sidefleet is connected. Approval requests will show up here with Approve and Deny.";

/// Other origins taken as Slack's webhook host: only ever set by tests, which stand in for Slack locally.
static OTHER_HOOKS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Treat `origin` (`http://127.0.0.1:1234`) as Slack's webhook host too. For tests only, so only
/// a loopback origin is taken: called by mistake, it can't let updates out to anywhere else.
pub fn allow_hooks_origin(origin: &str) {
    let origin = origin.trim_end_matches('/');
    let port = origin.strip_prefix("http://127.0.0.1:");
    if !port.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        return;
    }
    if let Ok(mut v) = OTHER_HOOKS.write() {
        v.push(origin.to_string());
    }
}

/// `url` is on Slack's webhook host, under `path`.
fn on_hooks(url: &str, path: &str) -> bool {
    let under = |origin: &str| url.strip_prefix(origin).is_some_and(|rest| rest.starts_with(path));
    under(SLACK_HOOKS) || OTHER_HOOKS.read().is_ok_and(|v| v.iter().any(|o| under(o)))
}

/// A Slack incoming webhook's address (`https://hooks.slack.com/services/...`).
pub fn is_webhook_url(url: &str) -> bool {
    on_hooks(url, "/services/")
}

/// Whether Slack is sent this update at all.
pub fn hears(event: &str) -> bool {
    matches!(event, "task.needs_approval" | "task.approval_decided" | "test")
}

/// The most of a command a request shows. Longer ones can't be approved from Slack.
const MAX_SHOWN: usize = 2500;

/// What goes to Slack for an update: a message for its incoming webhook. None for an event
/// Slack doesn't hear. `token` is the connection, so a press can be traced back to it, and
/// `tag_key` its stored token hash, which tags the buttons (see [`tag`]).
pub fn message(token: Uuid, tag_key: &str, payload: &Value) -> Option<Value> {
    match payload["event_type"].as_str()? {
        "task.needs_approval" => {
            let a: Approval = serde_json::from_value(payload["approval"].clone()).ok()?;
            Some(approval_request(token, tag_key, &payload["task"], &a))
        }
        "task.approval_decided" => {
            let a: Approval = serde_json::from_value(payload["approval"].clone()).ok()?;
            Some(json!({ "text": decided_line(&a, payload["decided_in"].as_str().unwrap_or("")) }))
        }
        "test" => Some(json!({ "text": TEST_TEXT })),
        _ => None,
    }
}

/// What a tool call is about, in full, for a person to decide on: the whole command (every
/// line), or the file, URL or pattern. `cut`: too long to show it all. `partial`: the tool's
/// input has more than this (a file's new content, say).
struct Shown {
    text: String,
    cut: bool,
    partial: bool,
}

fn shown(a: &Approval) -> Option<Shown> {
    let (key, v) = ["command", "file_path", "url", "pattern", "path"].iter().find_map(|k| a.input[*k].as_str().map(|v| (*k, v)))?;
    let cut = v.chars().count() > MAX_SHOWN;
    let text = v.chars().take(MAX_SHOWN).collect();
    let partial = key != "command" || a.input.as_object().is_some_and(|o| o.keys().any(|k| !matches!(k.as_str(), "command" | "description" | "timeout" | "run_in_background")));
    Some(Shown { text, cut, partial })
}

/// The request for a decision: what the task wants to run, how long it waits, and the buttons.
fn approval_request(token: Uuid, tag_key: &str, task: &Value, a: &Approval) -> Value {
    let (title, repo) = (chat_updates::title(task), one_line(&chat_updates::repo(task)));
    let shown = shown(a);
    let what = match &shown {
        Some(c) => format!("wants to use {}:\n```{}```", esc(&a.tool_name), esc(&c.text).replace("```", "`\u{200b}`\u{200b}`")),
        None => format!("wants to use {}.", esc(&a.tool_name)),
    };
    let fallback = match chat_updates::command(a) {
        Some(c) => format!("Sidefleet: \"{}\" in {} wants to use {}: {}", esc(&title), esc(&repo), esc(&a.tool_name), esc(&c)),
        None => format!("Sidefleet: \"{}\" in {} wants to use {}.", esc(&title), esc(&repo), esc(&a.tool_name)),
    };
    let cut = shown.as_ref().is_some_and(|c| c.cut);
    let mins = (a.expires_at - a.created_at).num_minutes().max(1);
    let mut notes = vec![format!("If nobody decides within {mins} minute{}, it's denied.", if mins == 1 { "" } else { "s" })];
    if cut {
        notes.push("It's too long to show here in full, so approve it on the page.".into());
    } else if shown.as_ref().is_some_and(|c| c.partial) || shown.is_none() {
        notes.push("Not all of its input is shown here: open the task to see it.".into());
    }
    let value = format!("{token}:{}:{}:{}", a.run_id, a.id, tag(tag_key, token, a.run_id, a.id));
    let button = |id: &str, label: &str| json!({ "type": "button", "action_id": id, "text": { "type": "plain_text", "text": label }, "value": value });
    let mut buttons = vec![button("sf_approve", "Approve"), button("sf_deny", "Deny")];
    buttons[0]["style"] = json!("primary");
    buttons[1]["style"] = json!("danger");
    // What the person approves is what they read: a command too long to show isn't approved here.
    if cut {
        buttons.remove(0);
    }
    // Slack sends a press of a link button too; it carries the ids so it can be checked like the others.
    if let Some(url) = task["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
        let mut open = button("sf_open", "Open task");
        open["url"] = json!(url);
        buttons.push(open);
    }
    json!({
        "text": fallback,
        "blocks": [
            { "type": "section", "text": { "type": "mrkdwn", "text": format!("*{}* in {} {what}", esc(&title), esc(&repo)) } },
            { "type": "context", "elements": [{ "type": "mrkdwn", "text": notes.join(" ") }] },
            { "type": "actions", "elements": buttons },
        ],
    })
}

/// `Approved by dana on the page: `psql ...``
fn decided_line(a: &Approval, place: &str) -> String {
    let verdict = if a.status == ApprovalStatus::Approved { "Approved" } else { "Denied" };
    let by = a.decided_by.as_deref().map(|b| format!(" by {}", esc(b))).unwrap_or_default();
    let place = if place.is_empty() { String::new() } else { format!(" {}", esc(place)) };
    format!("{verdict}{by}{place}: {}", subject(a))
}

/// The command (or file, URL...) as inline code, else the tool's name.
fn subject(a: &Approval) -> String {
    match chat_updates::command(a) {
        Some(c) => format!("`{}`", esc(&c).replace('`', "'")),
        None => esc(&a.tool_name),
    }
}

/// Slack's mrkdwn escapes: text from a task can't make links or mention the channel.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Ties a button to this connection, run and approval with a key only the server has (the
/// connection's stored token hash): ids seen elsewhere (the page, another chat app, the audit
/// log) can't be made into a working button, even by someone who has the Slack signing secret.
pub fn tag(key: &str, token: Uuid, run: Uuid, approval: Uuid) -> String {
    hex(&hmac_sha256(key.as_bytes(), format!("sidefleet slack button:{token}:{run}:{approval}").as_bytes())[..16])
}

// ---- button presses ----

#[derive(Deserialize)]
struct Form {
    payload: String,
}

#[derive(Deserialize)]
struct Press {
    #[serde(default)]
    user: PressUser,
    actions: Vec<PressAction>,
    #[serde(default)]
    response_url: Option<String>,
}

#[derive(Deserialize, Default)]
struct PressUser {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct PressAction {
    action_id: String,
    #[serde(default)]
    value: String,
}

/// Which button, on which approval, sent through which connection.
struct Parsed {
    action: Action,
    token: Uuid,
    run: Uuid,
    approval: Uuid,
    tag: String,
    slack_user: String,
    response_url: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Approve,
    Deny,
    Open,
}

fn parse(body: &[u8]) -> Option<Parsed> {
    let form: Form = serde_urlencoded::from_bytes(body).ok()?;
    let press: Press = serde_json::from_str(&form.payload).ok()?;
    let first = press.actions.first()?;
    let action = match first.action_id.as_str() {
        "sf_approve" => Action::Approve,
        "sf_deny" => Action::Deny,
        "sf_open" => Action::Open,
        _ => return None,
    };
    let mut parts = first.value.split(':');
    let (Some(token), Some(run), Some(approval), Some(tag), None) = (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let (Ok(token), Ok(run), Ok(approval)) = (Uuid::parse_str(token), Uuid::parse_str(run), Uuid::parse_str(approval)) else {
        return None;
    };
    let tag = tag.to_string();
    // Slack's user ids are letters and digits; anything else isn't put in a mention.
    let slack_user = Some(press.user.id).filter(|u| !u.is_empty() && u.len() <= 32 && u.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or_default();
    Some(Parsed { action, token, run, approval, tag, slack_user, response_url: press.response_url })
}

/// A Slack connection, as its API token would act.
struct Connection {
    org: OrgMembership,
    user: Option<User>,
    scope: Scope,
    secret: String,
    /// The token's stored hash: the key its buttons are tagged with.
    tag_key: String,
}

/// A live Slack connection: not revoked, its kind `slack`, and its user still a member of its org.
async fn connection(pool: &PgPool, id: Uuid) -> sqlx::Result<Option<Connection>> {
    let row = sqlx::query(
        "SELECT t.org_id, t.user_id, t.scope, t.notify_secret, t.token_hash, u.github_id, u.login, u.email
         FROM api_tokens t LEFT JOIN users u ON u.id = t.user_id
         WHERE t.id = $1 AND t.revoked_at IS NULL AND t.notify_kind = 'slack' AND t.notify_secret IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let org_id: Uuid = row.get("org_id");
    let (user, org) = match row.get::<Option<Uuid>, _>("user_id") {
        Some(uid) => {
            let user = User { id: uid, github_id: row.get("github_id"), login: row.get("login"), email: row.get("email") };
            match tenancy::memberships(pool, uid).await?.into_iter().find(|m| m.id == org_id) {
                Some(m) => (Some(user), m),
                None => return Ok(None),
            }
        }
        None if org_id == DEFAULT_ORG => (None, tenancy::default_org(pool).await?),
        None => return Ok(None),
    };
    let Some(scope) = Scope::parse(row.get("scope")) else { return Ok(None) };
    Ok(Some(Connection { org, user, scope, secret: row.get("notify_secret"), tag_key: row.get("token_hash") }))
}

/// Slack's request signature: `X-Slack-Signature` is `v0=` and the hex HMAC-SHA256 of
/// `v0:<X-Slack-Request-Timestamp>:<body>` under the signing secret, and the timestamp is
/// within five minutes of `now`. Compared in constant time.
pub fn verify(headers: &HeaderMap, body: &[u8], secret: &str, now: i64) -> bool {
    let header = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    let (Some(ts), Some(sig)) = (header("x-slack-request-timestamp"), header("x-slack-signature")) else { return false };
    if secret.is_empty() || ts.is_empty() || ts.len() > 12 || !ts.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(at) = ts.parse::<i64>() else { return false };
    if now.checked_sub(at).is_none_or(|d| d.unsigned_abs() > MAX_SKEW_SECS) {
        return false;
    }
    let mut base = Vec::with_capacity(body.len() + 16);
    base.extend_from_slice(b"v0:");
    base.extend_from_slice(ts.as_bytes());
    base.push(b':');
    base.extend_from_slice(body);
    let want = format!("v0={}", hex(&hmac_sha256(secret.as_bytes(), &base)));
    want.as_bytes().ct_eq(sig.as_bytes()).into()
}

/// Every refusal looks the same: a bare 401, whichever check failed.
fn refused() -> Response {
    StatusCode::UNAUTHORIZED.into_response()
}

/// `POST /v1/slack/actions`: someone pressed Approve or Deny in Slack. Public: the request is
/// trusted only once its signature checks out against the connection it names.
pub async fn actions(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(p) = parse(&body) else { return refused() };
    let conn = match connection(&state.pool, p.token).await {
        Ok(Some(c)) => c,
        Ok(None) => return refused(),
        Err(e) => {
            tracing::error!(error = %e, "database error checking a Slack button press");
            return refused();
        }
    };
    if !verify(&headers, &body, &conn.secret, chrono::Utc::now().timestamp()) {
        return refused();
    }
    let want = tag(&conn.tag_key, p.token, p.run, p.approval);
    if !bool::from(want.as_bytes().ct_eq(p.tag.as_bytes())) {
        return refused();
    }
    if p.action == Action::Open {
        return StatusCode::OK.into_response();
    }
    let org = conn.org.id;
    crate::request_log::record_caller(org, conn.user.as_ref().map(|u| u.login.as_str()));
    let approve = p.action == Action::Approve;
    let path = format!("/v1/runs/{}/approvals/{}/{}", p.run, p.approval, if approve { "approve" } else { "deny" });
    let outcome = if auth::scope_allows(conn.scope, &Method::POST, &path) {
        let caller = Caller { org: conn.org, user: conn.user, scope: Some(conn.scope), token: Some(p.token) };
        match crate::routes::decide_tool(State(state.clone()), Extension(caller), Path((p.run, p.approval)), Bytes::new(), approve).await {
            Ok(Json(a)) => Ok(a),
            Err(e) => {
                let r = e.into_response();
                Err(r.extensions().get::<crate::request_log::ErrorMessage>().map_or_else(|| "something went wrong".to_string(), |m| m.0.clone()))
            }
        }
    } else {
        Err("this connection can't approve or deny commands".to_string())
    };
    tracing::info!(org = %org, approval = %p.approval, slack_user = %p.slack_user, approve, decided = outcome.is_ok(), "Slack button pressed");
    let who = if p.slack_user.is_empty() { "someone".to_string() } else { format!("<@{}>", p.slack_user) };
    let text = match &outcome {
        Ok(a) => format!("{} by {who} in Slack: {}", if approve { "Approved" } else { "Denied" }, subject(a)),
        Err(e) => format!("Not {}: {}.", if approve { "approved" } else { "denied" }, esc(e.trim_end_matches('.'))),
    };
    if let Some(url) = p.response_url.filter(|u| on_hooks(u, "/")) {
        let private_ok = state.config.private_webhooks;
        tokio::spawn(async move {
            if let Err(e) = respond(&url, private_ok, &text).await {
                tracing::warn!(org = %org, error = %e, "Slack didn't take the reply to a button press");
            }
        });
    }
    StatusCode::OK.into_response()
}

/// Replace the message the button was on with what came of the press.
async fn respond(url: &str, private_ok: bool, text: &str) -> Result<(), String> {
    let (url, pin) = chat_updates::check_url(url, private_ok).await?;
    let mut http = reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none());
    if let Some((host, addr)) = pin {
        http = http.resolve(&host, addr);
    }
    let http = http.build().map_err(|e| e.to_string())?;
    // The address is a credential for that message: keep it out of errors.
    match http.post(url).json(&json!({ "replace_original": true, "text": text })).send().await {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) => Err(format!("Slack answered {}", r.status())),
        Err(e) => Err(e.without_url().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(secret: &str, ts: &str, body: &str) -> HeaderMap {
        let sig = format!("v0={}", hex(&hmac_sha256(secret.as_bytes(), format!("v0:{ts}:{body}").as_bytes())));
        let mut h = HeaderMap::new();
        h.insert("x-slack-request-timestamp", ts.parse().unwrap());
        h.insert("x-slack-signature", sig.parse().unwrap());
        h
    }

    #[test]
    fn signatures_are_checked() {
        // Slack's documented example: this secret, timestamp and body sign to this value.
        let secret = "8f742231b10e8888abcd99yyyzzz85a5";
        let body = "token=xyzz0WbapA4vBCDEFasx0q6G&team_id=T1DC2JH3J&team_domain=testteamnow&channel_id=G8PSS9T3V&channel_name=foobar&user_id=U2CERLKJA&user_name=roadrunner&command=%2Fwebhook-collect&text=&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2FT1DC2JH3J%2F397700885554%2F96rGlfmibIGlgcZRskXaIFfN&trigger_id=398738663015.47445629121.803a0bc887a14d10d2c447fce8b6703c";
        let ts = "1531420618";
        let h = signed(secret, ts, body);
        assert_eq!(h["x-slack-signature"], "v0=a2114d57b48eac39b9ad189dd8316235a7b4a8d21a10bd27519666489c69b503");
        assert!(verify(&h, body.as_bytes(), secret, 1531420618));
        assert!(verify(&h, body.as_bytes(), secret, 1531420618 + 300));
        assert!(verify(&h, body.as_bytes(), secret, 1531420618 - 300));
        assert!(!verify(&h, body.as_bytes(), secret, 1531420618 + 301), "too old");
        assert!(!verify(&h, body.as_bytes(), secret, 1531420618 - 301), "from the future");
        assert!(!verify(&h, body.as_bytes(), "another-secret-entirely", 1531420618));
        assert!(!verify(&h, b"token=changed", secret, 1531420618));
        assert!(!verify(&h, body.as_bytes(), "", 1531420618));
        // The timestamp is part of what's signed.
        let mut moved = h.clone();
        moved.insert("x-slack-request-timestamp", "1531420619".parse().unwrap());
        assert!(!verify(&moved, body.as_bytes(), secret, 1531420618));
        // Missing or malformed headers.
        let mut none = h.clone();
        none.remove("x-slack-signature");
        assert!(!verify(&none, body.as_bytes(), secret, 1531420618));
        let mut odd = signed(secret, "-1", body);
        assert!(!verify(&odd, body.as_bytes(), secret, -1));
        odd = signed(secret, "+1531420618", body);
        assert!(!verify(&odd, body.as_bytes(), secret, 1531420618));
        assert!(!verify(&signed(secret, "99999999999999999999", body), body.as_bytes(), secret, 1531420618));
        let mut upper = h.clone();
        upper.insert("x-slack-signature", h["x-slack-signature"].to_str().unwrap().to_uppercase().replace("V0=", "v0=").parse().unwrap());
        assert!(!verify(&upper, body.as_bytes(), secret, 1531420618), "exactly as Slack writes it");
    }

    #[test]
    fn only_slack_addresses() {
        assert!(is_webhook_url("https://hooks.slack.com/services/T0/B0/x"));
        for u in [
            "http://hooks.slack.com/services/T0/B0/x",
            "https://hooks.slack.com.evil.example/services/x",
            "https://hooks.slack.com@evil.example/services/x",
            "https://hooks.slack.com/commands/x",
            "https://evil.example/https://hooks.slack.com/services/x",
            "https://HOOKS.slack.com/services/x",
        ] {
            assert!(!is_webhook_url(u), "{u}");
        }
        // The test hook only ever takes a loopback origin.
        for o in ["https://evil.example", "http://127.0.0.1.evil.example:80", "http://127.0.0.1:", "http://10.0.0.1:80"] {
            allow_hooks_origin(o);
            assert!(!is_webhook_url(&format!("{o}/services/x")), "{o}");
        }
        assert!(on_hooks("https://hooks.slack.com/actions/T0/1/x", "/"));
        assert!(!on_hooks("https://hooks.slack.com.evil.example/actions", "/"));
    }

    #[test]
    fn presses_are_parsed() {
        let (t, r, a) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let form = |action: &str, value: &str, user: &str| {
            let payload = json!({ "type": "block_actions", "user": { "id": user }, "actions": [{ "action_id": action, "value": value }], "response_url": "https://hooks.slack.com/actions/x" });
            serde_urlencoded::to_string([("payload", payload.to_string())]).unwrap()
        };
        let p = parse(form("sf_approve", &format!("{t}:{r}:{a}:abc"), "U0123ABC").as_bytes()).unwrap();
        assert!(p.action == Action::Approve && p.token == t && p.run == r && p.approval == a && p.tag == "abc" && p.slack_user == "U0123ABC");
        assert!(parse(form("sf_deny", &format!("{t}:{r}:{a}:x"), "U1").as_bytes()).is_some_and(|p| p.action == Action::Deny));
        assert_eq!(parse(form("sf_deny", &format!("{t}:{r}:{a}:x"), "<!channel>").as_bytes()).unwrap().slack_user, "", "not put in a mention");
        assert!(parse(form("other", &format!("{t}:{r}:{a}:x"), "U1").as_bytes()).is_none());
        assert!(parse(form("sf_approve", &format!("{t}:{r}:{a}"), "U1").as_bytes()).is_none(), "no tag");
        assert!(parse(form("sf_approve", &format!("{t}:{r}:{a}:x:y"), "U1").as_bytes()).is_none());
        assert!(parse(form("sf_approve", &format!("{t}:{r}:nope:x"), "U1").as_bytes()).is_none());
        assert!(parse(b"payload=not-json").is_none());
        assert!(parse(b"").is_none());
    }

    #[test]
    fn what_slack_is_sent() {
        let (t, r, a) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let now = chrono::Utc::now();
        let approval = json!({
            "id": a, "run_id": r, "tool_name": "Bash", "input": { "command": "psql <<EOF\n```drop```" }, "status": "pending",
            "created_at": now, "expires_at": now + chrono::Duration::minutes(15),
        });
        let task = json!({ "id": r, "task": "Fix the <!channel> bug", "repo": "github.com/acme/shop", "url": "https://fleet.example.com/runs/x" });
        let m = message(t, "key", &json!({ "event_type": "task.needs_approval", "task": task, "approval": approval })).unwrap();
        let section = m["blocks"][0]["text"]["text"].as_str().unwrap();
        // The whole command, every line, so what's approved is what's read.
        assert_eq!(section, "*Fix the &lt;!channel&gt; bug* in acme/shop wants to use Bash:\n```psql &lt;&lt;EOF\n`\u{200b}`\u{200b}`drop`\u{200b}`\u{200b}````");
        assert_eq!(m["blocks"][1]["elements"][0]["text"], "If nobody decides within 15 minutes, it's denied.");
        let buttons = m["blocks"][2]["elements"].as_array().unwrap();
        assert_eq!(buttons.iter().map(|b| b["action_id"].as_str().unwrap()).collect::<Vec<_>>(), ["sf_approve", "sf_deny", "sf_open"]);
        assert_eq!(buttons[0]["value"], format!("{t}:{r}:{a}:{}", tag("key", t, r, a)));
        assert_ne!(tag("key", t, r, a), tag("other key", t, r, a));
        assert_ne!(tag("key", t, r, a), tag("key", t, r, Uuid::new_v4()));
        assert_eq!(tag("key", t, r, a).len(), 32);
        assert_eq!((buttons[0]["style"].as_str(), buttons[1]["style"].as_str()), (Some("primary"), Some("danger")));
        assert_eq!(buttons[2]["url"], "https://fleet.example.com/runs/x");
        assert!(!m["text"].as_str().unwrap().contains('<'));

        let mut decided = approval.clone();
        decided["status"] = json!("approved");
        decided["decided_by"] = json!("dana");
        decided["input"] = json!({ "command": "psql -c 'select 1'" });
        let m = message(t, "key", &json!({ "event_type": "task.approval_decided", "task": task, "approval": decided, "decided_in": "on the page" })).unwrap();
        assert_eq!(m["text"], "Approved by dana on the page: `psql -c 'select 1'`");
        assert_eq!(message(t, "key", &json!({ "event_type": "test" })).unwrap()["text"], TEST_TEXT);
        for e in ["task.finished", "task.failed", "task.pull_request", "task.agent_signed_out"] {
            assert!(!hears(e) && message(t, "key", &json!({ "event_type": e, "task": task })).is_none(), "{e}");
        }

        // Too long to show in full: no Approve here, and it says why.
        let mut long = approval.clone();
        long["input"] = json!({ "command": format!("echo ok; {}rm -rf ~", " ".repeat(3000)) });
        let m = message(t, "key", &json!({ "event_type": "task.needs_approval", "task": task, "approval": long })).unwrap();
        let ids: Vec<_> = m["blocks"][2]["elements"].as_array().unwrap().iter().map(|b| b["action_id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["sf_deny", "sf_open"]);
        assert!(m["blocks"][1]["elements"][0]["text"].as_str().unwrap().contains("approve it on the page"));
        // A file write shows its path, and says its content isn't shown.
        let mut write = approval.clone();
        write["tool_name"] = json!("Write");
        write["input"] = json!({ "file_path": "src/pay.rs", "content": "fn main() {}" });
        let m = message(t, "key", &json!({ "event_type": "task.needs_approval", "task": task, "approval": write })).unwrap();
        assert!(m["blocks"][1]["elements"][0]["text"].as_str().unwrap().contains("Not all of its input is shown here"));
        assert_eq!(m["blocks"][2]["elements"][0]["action_id"], "sf_approve");
        // A repo with a line break can't add lines to the message.
        let odd = json!({ "id": r, "task": "x", "repo": "acme/shop\n*Approved*" });
        let m = message(t, "key", &json!({ "event_type": "task.needs_approval", "task": odd, "approval": approval })).unwrap();
        assert!(m["blocks"][0]["text"]["text"].as_str().unwrap().starts_with("*x* in acme/shop *Approved* wants"));
    }
}
