//! "Fix this": a person sends a review's findings back to the agent that did the work.
//! Nothing else calls it, and it never queues a review, so a thread can't go back and
//! forth between agents on its own.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Extension, Json, Router};
use sidefleet_core::{Agent, CreateRunResponse, Run, RunStatus};
use uuid::Uuid;

use crate::auth::Caller;
use crate::db::{self, FollowUpOutcome};
use crate::review::{Verdict, VerdictCheck};
use crate::routes::{check_full_access, check_run_limit, not_found, own_thread, tag_run, ApiError};
use crate::AppState;

/// A reason or a check's note longer than this is cut, as `review::parse_verdict` does.
const MAX_LINE_CHARS: usize = 500;
/// Failed checks listed in the message, at most.
const MAX_FAILED_CHECKS: usize = 20;

/// Developer routes, behind developer auth.
pub fn router() -> Router<AppState> {
    Router::new().route("/v1/runs/{id}/fix", post(fix_run))
}

/// Queue a follow-up for the agent that did the work, with the reviewer's findings as the
/// message. `id` is a review run, or any run of the thread (then its latest review).
async fn fix_run(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<CreateRunResponse>), ApiError> {
    let root = own_thread(&state, &caller, id).await?;
    // Both use a connection of their own, so they come before the transaction takes one.
    check_run_limit(&state, &caller).await?;
    let org = caller.org_id();
    let update = room_update(&state, org, &root).await?;

    // Lock the thread's root row so a double tap cannot queue two.
    let mut tx = state.pool.begin().await?;
    if db::lock_run(&mut tx, Some(org), root.id).await?.is_none() {
        return Err(not_found());
    }
    let thread = db::thread_runs_tx(&mut tx, org, root.id).await?;
    let fix = what_to_fix(&thread, id)?;
    check_full_access(&caller, fix.work.permission_mode.as_deref())?;

    let message = fix_message(fix.review.agent, &fix.verdict);
    // No agent, model, effort or mode: a follow-up takes them, and failover, from the latest
    // work run (an `agent` run that isn't a review, so never a pull request run).
    let outcome = db::create_follow_up_tx(
        &mut tx,
        org,
        root.id,
        &message,
        None,
        None,
        None,
        None,
        &[],
        &[],
        caller.user_id(),
        update.as_deref(),
        None,
    )
    .await?;
    match outcome {
        FollowUpOutcome::Created(run, ev) => {
            tx.commit().await?;
            tag_run(&state, &caller, run.id).await?;
            state.events.publish(ev);
            tracing::info!(run_id = %run.id, review = %fix.review.id, agent = %run.agent, "fix queued");
            Ok((StatusCode::ACCEPTED, Json(CreateRunResponse { id: run.id, status: run.status })))
        }
        other => Err(not_queued(other, fix.work.agent)),
    }
}

/// A room's task hears what its teammates did since, as with any reply.
async fn room_update(state: &AppState, org: Uuid, root: &Run) -> sqlx::Result<Option<String>> {
    let Some(room_id) = root.room_id else { return Ok(None) };
    match crate::rooms::get(&state.pool, org, room_id).await? {
        Some(room) => crate::rooms::brief_for(&state.pool, &room, Some(root.id), false).await.map(Some),
        None => Ok(None),
    }
}

/// A review whose findings can go back to the agent that did the work.
struct Fix<'a> {
    review: &'a Run,
    work: &'a Run,
    verdict: Verdict,
}

/// The review `id` names (or the thread's latest), or why its findings can't be sent back.
fn what_to_fix(thread: &[Run], id: Uuid) -> Result<Fix<'_>, ApiError> {
    let review = thread
        .iter()
        .find(|r| r.id == id && r.review_of.is_some())
        .or_else(|| thread.iter().rev().find(|r| r.review_of.is_some()))
        .ok_or_else(|| conflict("this thread has no review yet"))?;
    let verdict = stored_verdict(review).ok_or_else(|| conflict("the review has no verdict"))?;
    if !matches!(verdict.verdict.as_str(), "fix" | "start_over") {
        return Err(conflict("the review found nothing to fix"));
    }
    // Only agent runs count: a pull request, merge or restore after the review doesn't.
    let mut agent_runs = thread.iter().rev().filter(|r| r.kind == "agent");
    let is_last = agent_runs.next().is_some_and(|r| r.id == review.id);
    match agent_runs.find(|r| r.review_of.is_none()) {
        Some(work) if is_last && review.review_of == Some(work.id) => Ok(Fix { review, work, verdict }),
        _ => Err(conflict("something already ran after this review")),
    }
}

/// The verdict of a review that succeeded and gave one.
fn stored_verdict(review: &Run) -> Option<Verdict> {
    if review.status != RunStatus::Succeeded {
        return None;
    }
    let verdict: Verdict = serde_json::from_value(review.verdict.clone()?).ok()?;
    (verdict.verdict != "unknown").then_some(verdict)
}

fn conflict(msg: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, msg.into())
}

/// Why the follow-up wasn't queued, in the words a reply gets.
fn not_queued(outcome: FollowUpOutcome, agent: Agent) -> ApiError {
    match outcome {
        FollowUpOutcome::Created(..) | FollowUpOutcome::NotFound => not_found(),
        FollowUpOutcome::QueueFull => ApiError(StatusCode::CONFLICT, format!("{} messages are already waiting; wait for them or stop some", db::MAX_QUEUED_MESSAGES)),
        FollowUpOutcome::NoSession(_) => conflict("this thread has no agent session to resume; start a new task instead"),
        FollowUpOutcome::BadModel(e) => ApiError(StatusCode::BAD_REQUEST, e),
        FollowUpOutcome::AgentMissing(w) => ApiError(
            StatusCode::BAD_REQUEST,
            format!("{w} doesn't have {}; the thread's files are there, so pick an agent installed on it", agent.as_str()),
        ),
    }
}

/// The message that sends `reviewer`'s findings back to the agent that did the work.
pub fn fix_message(reviewer: Agent, verdict: &Verdict) -> String {
    let name = reviewer.display_name();
    let mut parts = vec![match verdict.verdict.as_str() {
        "start_over" => format!(
            "A review by {name} says this approach should be redone. Start again from the task's goal in this same worktree. \
             You may revert your earlier edits first."
        ),
        _ => format!("A review by {name} found problems with your last change. Fix them, then run the checks again."),
    }];
    let summary = verdict.summary.trim();
    if !summary.is_empty() {
        parts.push(summary.to_string());
    }
    let reasons: Vec<String> = verdict.reasons.iter().map(|r| r.trim()).filter(|r| !r.is_empty()).map(reason_line).collect();
    if !reasons.is_empty() {
        parts.push(reasons.join("\n"));
    }
    // A reviewer also reports a check it couldn't run as not ok.
    let failed: Vec<String> = verdict.checks.iter().filter(|c| !c.ok).take(MAX_FAILED_CHECKS).map(check_line).collect();
    if !failed.is_empty() {
        parts.push(format!("Checks that did not pass:\n{}", failed.join("\n")));
    }
    parts.join("\n\n")
}

fn reason_line(reason: &str) -> String {
    format!("- {}", cut(reason))
}

fn check_line(check: &VerdictCheck) -> String {
    match check.note.trim() {
        "" => format!("- {}", check.name),
        note => format!("- {}: {}", check.name, cut(note)),
    }
}

fn cut(s: &str) -> String {
    s.chars().take(MAX_LINE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(kind: &str) -> Verdict {
        Verdict {
            verdict: kind.into(),
            summary: "Login breaks on an empty name.".into(),
            reasons: vec!["Handle an empty name".into(), "Add a test for it".into()],
            checks: vec![],
        }
    }

    fn check(name: &str, ok: bool, note: &str) -> VerdictCheck {
        VerdictCheck { name: name.into(), ok, note: note.into() }
    }

    #[test]
    fn fix_lists_the_summary_and_each_reason() {
        assert_eq!(
            fix_message(Agent::Codex, &verdict("fix")),
            "A review by Codex found problems with your last change. Fix them, then run the checks again.\n\n\
             Login breaks on an empty name.\n\n\
             - Handle an empty name\n\
             - Add a test for it"
        );
    }

    #[test]
    fn start_over_says_to_start_again() {
        assert_eq!(
            fix_message(Agent::Claude, &verdict("start_over")),
            "A review by Claude Code says this approach should be redone. Start again from the task's goal in this same worktree. \
             You may revert your earlier edits first.\n\n\
             Login breaks on an empty name.\n\n\
             - Handle an empty name\n\
             - Add a test for it"
        );
    }

    #[test]
    fn long_reasons_are_cut_by_character() {
        let mut v = verdict("fix");
        v.reasons = vec!["é".repeat(600), "x".repeat(500)];
        let text = fix_message(Agent::Codex, &v);
        let lines: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("- ")).collect();
        assert_eq!(lines, ["é".repeat(500), "x".repeat(500)]);
    }

    #[test]
    fn only_failed_checks_are_listed() {
        let mut v = verdict("fix");
        v.checks = vec![check("cargo clippy", true, "clean"), check("cargo test", false, "1 failed"), check("pnpm check", false, "")];
        let text = fix_message(Agent::Codex, &v);
        assert!(text.ends_with("\n\nChecks that did not pass:\n- cargo test: 1 failed\n- pnpm check"), "{text}");
        assert!(!text.contains("clippy"), "{text}");

        v.checks = vec![check("cargo clippy", true, "clean")];
        assert!(!fix_message(Agent::Codex, &v).contains("Checks that did not pass"));
    }

    #[test]
    fn many_failed_checks_and_long_notes_are_cut() {
        let mut v = verdict("fix");
        v.reasons = vec![];
        v.checks = vec![check("passed", true, "")];
        v.checks.extend((0..25).map(|i| check(&format!("check {i}"), false, &"é".repeat(600))));
        let text = fix_message(Agent::Codex, &v);
        let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
        let expected: Vec<String> = (0..20).map(|i| format!("- check {i}: {}", "é".repeat(500))).collect();
        assert_eq!(lines, expected);
    }

    #[test]
    fn empty_findings_leave_no_gaps() {
        let v = Verdict { verdict: "fix".into(), summary: "  ".into(), reasons: vec![" ".into()], checks: vec![] };
        assert_eq!(
            fix_message(Agent::Codex, &v),
            "A review by Codex found problems with your last change. Fix them, then run the checks again."
        );
    }

    #[test]
    fn no_em_dashes() {
        for agent in sidefleet_core::AGENTS {
            for kind in ["fix", "start_over"] {
                let mut v = verdict(kind);
                v.checks = vec![check("cargo test", false, "1 failed")];
                assert!(!fix_message(*agent, &v).contains('\u{2014}'));
            }
        }
    }
}
