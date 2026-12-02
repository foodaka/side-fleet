//! The activation funnel: the first time each org connects a machine, starts a task
//! and sees a task succeed, kept in `org_milestones` and read through the
//! `org_activation` view (HOSTED.md, "Activation"). Recording happens in the
//! background and never holds up or fails the request that reached the milestone.

use sidefleet_core::{Run, RunStatus};
use sqlx::PgPool;
use uuid::Uuid;

use crate::tenancy::DEFAULT_ORG;
use crate::AppState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Milestone {
    /// A machine registered in the org for the first time.
    MachineConnected,
    /// The org's first task was queued.
    TaskStarted,
    /// One of the org's ordinary tasks (not a restore, pull request or merge) succeeded.
    TaskFinished,
}

impl Milestone {
    pub fn as_str(self) -> &'static str {
        match self {
            Milestone::MachineConnected => "machine_connected",
            Milestone::TaskStarted => "task_started",
            Milestone::TaskFinished => "task_finished",
        }
    }

    /// What the org did, for the operator's message.
    pub fn done(self) -> &'static str {
        match self {
            Milestone::MachineConnected => "connected its first machine",
            Milestone::TaskStarted => "started its first task",
            Milestone::TaskFinished => "finished its first task",
        }
    }
}

/// `org` reached `m`. The first time, the row is stored and the operator hears about it.
pub fn reached(state: &AppState, org: Uuid, m: Milestone) {
    if org == DEFAULT_ORG {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        match record(&state.pool, org, m).await {
            Ok(Some((slug, since_sign_up))) => crate::notify::milestone(&state, &slug, m, since_sign_up).await,
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, %org, milestone = m.as_str(), "could not record an activation milestone"),
        }
    });
}

/// A run finished: an ordinary task that succeeded counts as `TaskFinished`.
pub fn run_finished(state: &AppState, org: Uuid, run: &Run) {
    if run.status == RunStatus::Succeeded && run.kind == "agent" {
        reached(state, org, Milestone::TaskFinished);
    }
}

/// Store the milestone unless the org already has it. When this was the first time,
/// returns the org's slug and how long after it signed up.
async fn record(pool: &PgPool, org: Uuid, m: Milestone) -> sqlx::Result<Option<(String, chrono::Duration)>> {
    let row: Option<(String, i64)> = sqlx::query_as(
        "WITH ins AS (
             INSERT INTO org_milestones (org_id, milestone) VALUES ($1, $2)
             ON CONFLICT DO NOTHING RETURNING org_id, at)
         SELECT o.slug, floor(extract(epoch FROM ins.at - o.created_at))::bigint
           FROM ins JOIN orgs o ON o.id = ins.org_id",
    )
    .bind(org)
    .bind(m.as_str())
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(slug, secs)| (slug, chrono::Duration::seconds(secs))))
}
