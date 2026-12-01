//! Policies: what an org allows, holds for approval or denies. Stored per org. An org
//! gets [`SEEDS`] when it first picks an enforcement mode other than `off`, and each mode
//! after that rewrites the seeded policies to its [`Preset`], leaving hand-edited ones be.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sidefleet_core::policy::{Decision, Rule};
use sqlx::{postgres::PgRow, PgPool, Row};
use uuid::Uuid;

use super::agents::AgentRow;
use super::audit::{self, Actor, Investigate, NewRecord};

#[derive(Debug, Clone, Serialize)]
pub struct Policy {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub scope: String,
    pub applies_to: String,
    pub tools: Vec<String>,
    pub category: String,
    pub decision: String,
    pub priority: i32,
    pub active: bool,
    pub builtin: bool,
    #[serde(skip)]
    pub builtin_key: Option<String>,
    /// A seeded policy someone changed by hand: presets leave it alone.
    pub edited: bool,
    /// What the agent and the thread are told when this policy holds or blocks a call.
    pub guidance: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub updated_by: Option<String>,
}

impl Policy {
    pub fn rule(&self) -> Rule {
        Rule {
            id: self.id,
            name: self.name.clone(),
            priority: self.priority,
            decision: Decision::parse(&self.decision).unwrap_or(Decision::Deny),
            tools: self.tools.clone(),
        }
    }

    /// `organisation, priority 10` / `team Platform, priority 20`.
    pub fn scope_label(&self) -> String {
        let s = match self.scope.as_str() {
            "team" => format!("team {}", self.applies_to),
            "agent" => "one agent".to_string(),
            "repo" => format!("repo {}", self.applies_to),
            _ => "organisation".to_string(),
        };
        format!("{s}, priority {}", self.priority)
    }

    /// Whether this policy covers a call by `agent` from a task in `repo`.
    pub fn applies(&self, agent: Option<&AgentRow>, repo: Option<&str>) -> bool {
        match self.scope.as_str() {
            "org" => true,
            "team" => agent.is_some_and(|a| !a.team.is_empty() && a.team.eq_ignore_ascii_case(self.applies_to.trim())),
            "agent" => agent.is_some_and(|a| a.id.to_string() == self.applies_to.trim()),
            "repo" => repo.is_some_and(|r| !r.is_empty() && r == self.applies_to.trim()),
            _ => false,
        }
    }
}

const COLS: &str = "id, name, description, scope, applies_to, tools, category, decision, priority, active, builtin, edited, guidance, created_at, updated_at, updated_by";

fn row_to_policy(r: &PgRow) -> Policy {
    let builtin: Option<String> = r.get("builtin");
    Policy {
        id: r.get("id"),
        name: r.get("name"),
        description: r.get("description"),
        scope: r.get("scope"),
        applies_to: r.get("applies_to"),
        tools: r.get("tools"),
        category: r.get("category"),
        decision: r.get("decision"),
        priority: r.get("priority"),
        active: r.get("active"),
        builtin: builtin.as_deref() == Some("default_deny"),
        builtin_key: builtin,
        edited: r.get("edited"),
        guidance: r.get("guidance"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
        updated_by: r.get("updated_by"),
    }
}

/// A seeded policy. Each preset decides whether it is on and what it decides.
pub struct Seed {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub tools: &'static [&'static str],
    pub category: &'static str,
    pub priority: i32,
    pub guidance: &'static str,
}

/// The rules an enforcing mode starts from. `watch` checks against `Balanced`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Balanced,
    Strict,
}

impl Preset {
    pub fn for_mode(mode: &str) -> Option<Preset> {
        match mode {
            "watch" | "balanced" => Some(Preset::Balanced),
            "strict" => Some(Preset::Strict),
            _ => None,
        }
    }

    /// (decision, active) for seed `key`.
    pub fn rule(self, key: &str) -> (&'static str, bool) {
        let strict = self == Preset::Strict;
        match key {
            "destructive" | "protected_branches" | "default_deny" => ("deny", true),
            "production_data" | "credentials" | "deploys" => ("require_approval", true),
            "shell" | "mcp" if strict => ("require_approval", true),
            // Strict leaves writes outside the worktree to the default deny.
            "outside" => ("allow", !strict),
            _ => ("allow", true),
        }
    }
}

pub const SEEDS: &[Seed] = &[
    Seed { key: "destructive", name: "Destructive production ops", description: "Blocks deletes, drops and truncates against production data.",
           tools: &["database.write: DELETE, DROP, TRUNCATE", "shell.exec: terraform destroy"], category: "Delete production data", priority: 1,
           guidance: "deleting or dropping data isn't allowed; change the query so it only reads, or ask a person to run it." },
    Seed { key: "protected_branches", name: "Push to protected branches", description: "Agents open pull requests. They never push to main or release branches.",
           tools: &["git.push: main, master, release/*"], category: "Source control", priority: 5,
           guidance: "pushing to main isn't allowed; push the task branch and open a pull request instead." },
    Seed { key: "production_data", name: "Production data access", description: "Any read or write against a production database needs a human.",
           tools: &["database.query", "shell.exec: psql, mysql"], category: "Access production database", priority: 10,
           guidance: "querying a production database needs a person's OK; wait for it, or use a local or staging database." },
    Seed { key: "credentials", name: "External credentials", description: "Reading a secret Sidefleet does not manage needs approval every time.",
           tools: &["secrets.read"], category: "Access external credentials", priority: 15,
           guidance: "reading a secret needs a person's OK; wait for it, or work without the credential." },
    Seed { key: "deploys", name: "Production deploys", description: "Deploying to production needs sign-off.",
           tools: &["deploy.*", "shell.exec: terraform apply"], category: "Deploy to production", priority: 20,
           guidance: "deploying needs a person's OK; wait for it, or stop at a plan or a dry run." },
    Seed { key: "task_branches", name: "Push task branches", description: "Agents may push the branches they work on.",
           tools: &["git.push"], category: "Source control", priority: 60, guidance: "" },
    Seed { key: "shell", name: "Shell in worktree", description: "Shell commands run inside the task worktree.",
           tools: &["shell.exec"], category: "Execute shell commands", priority: 90,
           guidance: "shell commands need a person's OK in this org; wait for it, or say what you would run." },
    Seed { key: "housekeeping", name: "Agent housekeeping", description: "To-do lists, plans, subagents and the agent's own background shells.",
           tools: &["agent.*"], category: "Agent bookkeeping", priority: 95, guidance: "" },
    Seed { key: "web", name: "Web access", description: "Fetching pages and searching the web.",
           tools: &["net.fetch"], category: "Network access", priority: 96, guidance: "" },
    Seed { key: "mcp", name: "MCP tools", description: "Tools from MCP servers reach other systems.",
           tools: &["mcp.*"], category: "Third-party tools", priority: 97,
           guidance: "tools that reach other systems need a person's OK in this org; wait for it." },
    Seed { key: "workspace", name: "Project workspace", description: "Read files anywhere and write inside the task repository checkout.",
           tools: &["fs.read", "fs.write"], category: "Read and create project files", priority: 100, guidance: "" },
    Seed { key: "temp", name: "Temporary files", description: "Scratch files such as screenshots in the temporary folder.",
           tools: &["fs.write.outside: /tmp/*, /private/tmp/*, /var/folders/*"], category: "Read and create project files", priority: 105, guidance: "" },
    Seed { key: "outside", name: "Writes outside the worktree", description: "Files written outside the task's checkout are recorded, not stopped.",
           tools: &["fs.write.outside"], category: "Write files elsewhere", priority: 110, guidance: "" },
    Seed { key: "default_deny", name: "Default deny", description: "Anything no other policy allows is denied, including when evaluation is unavailable.",
           tools: &["*"], category: "Everything else", priority: 1000,
           guidance: "no rule allows this action; do it another way, or ask a person to add a rule for it." },
];

/// Make `org`'s seeded policies match `preset`: create them the first time, then rewrite
/// the ones nobody edited by hand. Returns the hand-edited ones it left alone.
pub async fn apply_preset(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, org: Uuid, preset: Preset) -> sqlx::Result<Vec<Policy>> {
    let first = sqlx::query("UPDATE orgs SET policies_seeded = true WHERE id = $1 AND NOT policies_seeded").bind(org).execute(&mut **tx).await?.rows_affected() > 0;
    let mut skipped = Vec::new();
    for seed in SEEDS {
        let (decision, active) = preset.rule(seed.key);
        let row = sqlx::query(&format!("SELECT {COLS} FROM policies WHERE org_id = $1 AND builtin = $2 FOR UPDATE")).bind(org).bind(seed.key).fetch_optional(&mut **tx).await?;
        match row.as_ref().map(row_to_policy) {
            Some(p) if p.edited => skipped.push(p),
            Some(p) => {
                sqlx::query("UPDATE policies SET decision = $2, active = $3, updated_at = now(), updated_by = 'Sidefleet' WHERE id = $1")
                    .bind(p.id)
                    .bind(decision)
                    .bind(active)
                    .execute(&mut **tx)
                    .await?;
            }
            // A policy added to the seeds since the org was seeded (or deleted since) is
            // created only the first time.
            None if !first && seed.key != "outside" => {}
            None => {
                sqlx::query(
                    "INSERT INTO policies (id, org_id, name, description, scope, tools, category, decision, priority, active, builtin, guidance, updated_by)
                     VALUES ($1, $2, $3, $4, 'org', $5, $6, $7, $8, $9, $10, $11, 'Sidefleet')",
                )
                .bind(Uuid::new_v4())
                .bind(org)
                .bind(seed.name)
                .bind(seed.description)
                .bind(seed.tools.iter().map(|t| t.to_string()).collect::<Vec<_>>())
                .bind(seed.category)
                .bind(decision)
                .bind(seed.priority)
                .bind(active)
                .bind(seed.key)
                .bind(seed.guidance)
                .execute(&mut **tx)
                .await?;
            }
        }
    }
    if first {
        audit::append(
            tx,
            org,
            NewRecord {
                actor: Actor::system(),
                event: "policy.seeded",
                agent_id: None,
                target: "Default policies".into(),
                detail: format!("{} policies, default deny at priority 1000", SEEDS.len()),
                data: Investigate {
                    what: "The org got Sidefleet's default policies.".into(),
                    agent: "Every agent".into(),
                    owner: "Not applicable".into(),
                    permissions: "Defaults: workspace and shell allowed, production access held for approval, the rest denied".into(),
                    policy: "All default policies".into(),
                    approval: "Not applicable".into(),
                    decided_by: "Sidefleet".into(),
                    outcome: "Live from the next tool call".into(),
                },
            },
        )
        .await?;
    }
    Ok(skipped)
}

/// The org's policies (none until it picks a mode other than `off`).
pub async fn list(pool: &PgPool, org: Uuid) -> sqlx::Result<Vec<Policy>> {
    let rows = sqlx::query(&format!("SELECT {COLS} FROM policies WHERE org_id = $1 ORDER BY priority, name")).bind(org).fetch_all(pool).await?;
    Ok(rows.iter().map(row_to_policy).collect())
}

pub async fn get(pool: &PgPool, org: Uuid, id: Uuid) -> sqlx::Result<Option<Policy>> {
    let row = sqlx::query(&format!("SELECT {COLS} FROM policies WHERE org_id = $1 AND id = $2")).bind(org).bind(id).fetch_optional(pool).await?;
    Ok(row.as_ref().map(row_to_policy))
}

/// The active policies that apply to a call by `agent` from a task in `repo` (org-wide
/// ones only without either).
pub async fn for_agent(pool: &PgPool, org: Uuid, agent: Option<&AgentRow>, repo: Option<&str>) -> sqlx::Result<Vec<Policy>> {
    Ok(list(pool, org).await?.into_iter().filter(|p| p.active && p.applies(agent, repo)).collect())
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PolicyInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub scope: Option<String>,
    pub applies_to: Option<String>,
    pub tools: Option<Vec<String>>,
    pub category: Option<String>,
    pub decision: Option<String>,
    pub priority: Option<i32>,
    pub active: Option<bool>,
    pub guidance: Option<String>,
}

/// A policy after applying `input` to `base`, checked. Err is what to tell the caller.
pub fn merged(base: Option<&Policy>, input: &PolicyInput) -> Result<Policy, String> {
    let now = Utc::now();
    let mut p = base.cloned().unwrap_or(Policy {
        id: Uuid::new_v4(),
        name: String::new(),
        description: String::new(),
        scope: "org".into(),
        applies_to: String::new(),
        tools: vec![],
        category: String::new(),
        decision: String::new(),
        priority: 100,
        active: true,
        builtin: false,
        builtin_key: None,
        edited: false,
        guidance: String::new(),
        created_at: now,
        updated_at: now,
        updated_by: None,
    });
    if let Some(v) = &input.name {
        p.name = v.trim().chars().take(120).collect();
    }
    if let Some(v) = &input.description {
        p.description = v.trim().chars().take(1000).collect();
    }
    if let Some(v) = &input.scope {
        p.scope = v.trim().to_lowercase();
    }
    if let Some(v) = &input.applies_to {
        p.applies_to = v.trim().chars().take(200).collect();
    }
    if let Some(v) = &input.tools {
        p.tools = v.iter().map(|t| t.trim().chars().take(300).collect::<String>()).filter(|t| !t.is_empty()).take(50).collect();
    }
    if let Some(v) = &input.category {
        p.category = v.trim().chars().take(120).collect();
    }
    if let Some(v) = &input.decision {
        p.decision = v.trim().to_string();
    }
    if let Some(v) = input.priority {
        p.priority = v;
    }
    if let Some(v) = input.active {
        p.active = v;
    }
    if let Some(v) = &input.guidance {
        p.guidance = v.trim().chars().take(300).collect();
    }
    if p.name.is_empty() {
        return Err("a policy needs a name".into());
    }
    if !matches!(p.scope.as_str(), "org" | "team" | "agent" | "repo") {
        return Err("scope must be org, team, agent or repo".into());
    }
    if p.scope == "org" {
        p.applies_to.clear();
    } else if p.applies_to.is_empty() {
        return Err(format!("a {} policy needs applies_to", p.scope));
    }
    if p.scope == "agent" && Uuid::parse_str(&p.applies_to).is_err() {
        return Err("an agent policy's applies_to is the agent's id".into());
    }
    if p.tools.is_empty() {
        return Err("a policy needs at least one tool pattern".into());
    }
    if Decision::parse(&p.decision).is_none() {
        return Err("decision must be allow, require_approval or deny".into());
    }
    if !(1..=100_000).contains(&p.priority) {
        return Err("priority must be between 1 and 100000".into());
    }
    if p.builtin && p.tools != ["*"] {
        return Err("the Default deny policy always matches everything (`*`)".into());
    }
    Ok(p)
}

pub async fn insert(pool: &PgPool, org: Uuid, p: &Policy, by: &str) -> sqlx::Result<Policy> {
    let row = sqlx::query(&format!(
        "INSERT INTO policies (id, org_id, name, description, scope, applies_to, tools, category, decision, priority, active, updated_by, guidance)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) RETURNING {COLS}"
    ))
    .bind(p.id)
    .bind(org)
    .bind(&p.name)
    .bind(&p.description)
    .bind(&p.scope)
    .bind(&p.applies_to)
    .bind(&p.tools)
    .bind(&p.category)
    .bind(&p.decision)
    .bind(p.priority)
    .bind(p.active)
    .bind(by)
    .bind(&p.guidance)
    .fetch_one(pool)
    .await?;
    Ok(row_to_policy(&row))
}

pub async fn update(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, org: Uuid, p: &Policy, by: &str) -> sqlx::Result<Policy> {
    let row = sqlx::query(&format!(
        "UPDATE policies SET name = $3, description = $4, scope = $5, applies_to = $6, tools = $7, category = $8, decision = $9,
                priority = $10, active = $11, updated_by = $12, updated_at = now(), guidance = $13,
                edited = edited OR builtin IS NOT NULL
          WHERE org_id = $1 AND id = $2 RETURNING {COLS}"
    ))
    .bind(org)
    .bind(p.id)
    .bind(&p.name)
    .bind(&p.description)
    .bind(&p.scope)
    .bind(&p.applies_to)
    .bind(&p.tools)
    .bind(&p.category)
    .bind(&p.decision)
    .bind(p.priority)
    .bind(p.active)
    .bind(by)
    .bind(&p.guidance)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row_to_policy(&row))
}

/// `Allowed` / `Approval required` / `Denied`.
pub fn decision_label(d: &str) -> &'static str {
    match d {
        "allow" => "allowed",
        "require_approval" => "approval required",
        _ => "denied",
    }
}

/// What changed between two versions of a policy, for the audit detail.
pub fn changes(old: &Policy, new: &Policy) -> String {
    let mut out = Vec::new();
    if old.name != new.name {
        out.push(format!("renamed from {}", old.name));
    }
    if old.decision != new.decision {
        out.push(format!("{} → {}", decision_label(&old.decision), decision_label(&new.decision)));
    }
    if old.priority != new.priority {
        out.push(format!("priority {} → {}", old.priority, new.priority));
    }
    if old.scope != new.scope || old.applies_to != new.applies_to {
        out.push(format!("scope {}", new.scope_label()));
    }
    if old.tools != new.tools {
        out.push(format!("tools: {}", new.tools.join("; ")));
    }
    if old.description != new.description || old.category != new.category || old.guidance != new.guidance {
        out.push("description".into());
    }
    if out.is_empty() {
        "no changes".into()
    } else {
        out.join(", ")
    }
}
