//! An org's enforcement mode: `off` (the default; nothing is checked), `watch` (every call
//! checked and recorded, nothing enforced), `balanced` and `strict` (enforced).

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::audit::{self, Actor, Investigate, NewRecord};
use super::policies::{self, Preset};

pub const MODES: &[&str] = &["off", "watch", "balanced", "strict"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Watch,
    Balanced,
    Strict,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        Some(match s {
            "off" => Mode::Off,
            "watch" => Mode::Watch,
            "balanced" => Mode::Balanced,
            "strict" => Mode::Strict,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Watch => "watch",
            Mode::Balanced => "balanced",
            Mode::Strict => "strict",
        }
    }
    /// Whether decisions are acted on (not just recorded).
    pub fn enforcing(self) -> bool {
        matches!(self, Mode::Balanced | Mode::Strict)
    }
    pub fn label(self) -> &'static str {
        match self {
            Mode::Off => "Off",
            Mode::Watch => "Watch only",
            Mode::Balanced => "Balanced",
            Mode::Strict => "Strict",
        }
    }
}

pub async fn get<'e, E: sqlx::PgExecutor<'e>>(ex: E, org: Uuid) -> sqlx::Result<Mode> {
    let m: Option<String> = sqlx::query_scalar("SELECT enforcement FROM orgs WHERE id = $1").bind(org).fetch_optional(ex).await?;
    Ok(m.as_deref().and_then(Mode::parse).unwrap_or(Mode::Off))
}

/// What `GET /v1/control/mode` answers.
pub async fn state(pool: &PgPool, org: Uuid) -> sqlx::Result<Value> {
    let r = sqlx::query(
        "SELECT o.enforcement, o.safety_chosen_at,
                (SELECT count(*) FROM agent_events e WHERE e.org_id = o.id AND e.type IN ('tool_call', 'permission_request')) AS decisions,
                (SELECT count(*) FROM approvals p WHERE p.org_id = o.id AND p.status = 'pending' AND p.expires_at > now()) AS pending
           FROM orgs o WHERE o.id = $1",
    )
    .bind(org)
    .fetch_one(pool)
    .await?;
    let edited: Vec<Value> = sqlx::query("SELECT id, name FROM policies WHERE org_id = $1 AND builtin IS NOT NULL AND edited ORDER BY priority")
        .bind(org)
        .fetch_all(pool)
        .await?
        .iter()
        .map(|p| json!({"id": p.get::<Uuid, _>("id"), "name": p.get::<String, _>("name")}))
        .collect();
    let chosen_at: Option<DateTime<Utc>> = r.get("safety_chosen_at");
    Ok(json!({
        "mode": r.get::<String, _>("enforcement"),
        "chosen": chosen_at.is_some(),
        "chosen_at": chosen_at,
        "edited": edited,
        "decisions": r.get::<i64, _>("decisions"),
        "pending_approvals": r.get::<i64, _>("pending"),
    }))
}

/// Switch `org` to `mode`, applying its preset. Returns the hand-edited policies left alone.
pub async fn set(pool: &PgPool, org: Uuid, mode: Mode, actor: &Actor) -> sqlx::Result<Vec<policies::Policy>> {
    let mut tx = pool.begin().await?;
    let before = get(&mut *tx, org).await?;
    sqlx::query("UPDATE orgs SET enforcement = $2, safety_chosen_at = COALESCE(safety_chosen_at, now()) WHERE id = $1")
        .bind(org)
        .bind(mode.as_str())
        .execute(&mut *tx)
        .await?;
    let skipped = match Preset::for_mode(mode.as_str()) {
        Some(p) => policies::apply_preset(&mut tx, org, p).await?,
        None => vec![],
    };
    if before != mode {
        let kept = if skipped.is_empty() { String::new() } else { format!("; kept by hand: {}", skipped.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")) };
        audit::append(
            &mut tx,
            org,
            NewRecord {
                actor: actor.clone(),
                event: "enforcement.changed",
                agent_id: None,
                target: "Enforcement mode".into(),
                detail: format!("{} → {}{kept}", before.label(), mode.label()),
                data: Investigate {
                    what: format!("{} set the org's enforcement mode to {}.", actor.name, mode.label()),
                    agent: "Every agent".into(),
                    owner: "Not applicable".into(),
                    permissions: match mode {
                        Mode::Off => "Nothing is checked".into(),
                        Mode::Watch => "Every call checked and recorded; nothing blocked".into(),
                        Mode::Balanced => "Destructive actions blocked; production needs approval".into(),
                        Mode::Strict => "Every command outside reading and editing files needs approval".into(),
                    },
                    policy: "Preset policies".into(),
                    approval: "Not applicable".into(),
                    decided_by: actor.name.clone(),
                    outcome: "Live from the next task".into(),
                },
            },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(skipped)
}

/// What watch mode saw since the mode was chosen, for Overview's "What your policies saw".
pub async fn insight(pool: &PgPool, org: Uuid) -> sqlx::Result<Value> {
    let since: Option<DateTime<Utc>> = sqlx::query_scalar("SELECT safety_chosen_at FROM orgs WHERE id = $1").bind(org).fetch_optional(pool).await?.flatten();
    let since = since.unwrap_or_else(|| Utc::now() - chrono::Duration::days(7));
    let c = sqlx::query(
        "SELECT count(*) FILTER (WHERE type IN ('tool_call', 'permission_request')) AS checked,
                count(*) FILTER (WHERE outcome = 'would_need_approval') AS would_need_approval,
                count(*) FILTER (WHERE outcome = 'would_deny') AS would_deny,
                count(DISTINCT run_id) FILTER (WHERE type = 'task_started') AS tasks
           FROM agent_events WHERE org_id = $1 AND at >= $2",
    )
    .bind(org)
    .bind(since)
    .fetch_one(pool)
    .await?;
    let items: Vec<Value> = sqlx::query(
        "SELECT e.outcome, e.action, e.tool, e.run_id, e.policy_id, e.policy_name, e.context->>'task' AS task
           FROM agent_events e WHERE e.org_id = $1 AND e.at >= $2 AND e.outcome IN ('would_need_approval', 'would_deny')
          ORDER BY (e.outcome = 'would_deny') DESC, e.at DESC LIMIT 10",
    )
    .bind(org)
    .bind(since)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|r| {
        json!({
            "outcome": r.get::<String, _>("outcome"), "command": r.get::<String, _>("action"), "tool": r.get::<String, _>("tool"),
            "task": r.get::<Option<String>, _>("task"), "run_id": r.get::<Option<Uuid>, _>("run_id"),
            "policy": r.get::<Option<Uuid>, _>("policy_id").map(|id| json!({"id": id, "name": r.get::<Option<String>, _>("policy_name")})),
        })
    })
    .collect();
    Ok(json!({
        "mode": get(pool, org).await?.as_str(),
        "since": since,
        "tasks": c.get::<i64, _>("tasks"),
        "checked": c.get::<i64, _>("checked"),
        "would_need_approval": c.get::<i64, _>("would_need_approval"),
        "would_deny": c.get::<i64, _>("would_deny"),
        "items": items,
    }))
}
