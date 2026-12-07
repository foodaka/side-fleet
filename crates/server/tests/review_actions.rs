//! The two review actions a person starts by hand: "Review" (`POST /v1/runs/:id/review`)
//! and "Fix this" (`POST /v1/runs/:id/fix`). Needs Postgres (docker compose up -d).

use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use sidefleet_core::{Agent, Capabilities, ClaudeAgent, CodexAgent, RepoInfo, Run, RunStatus};
use sidefleet_server::review::{MAX_FOCUS_CHARS, MAX_REVIEWS};
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};
use uuid::Uuid;

const NO_VERDICT: &str = "the review has no verdict";
const NOTHING_TO_FIX: &str = "the review found nothing to fix";
const ALREADY_RAN: &str = "something already ran after this review";
const FOCUS_INTRO: &str = "The person who asked for this review wants you to focus on:";

/// Someone using the control plane, and their one machine: `w1`, with repo `r`, Claude Code and Codex.
#[derive(Clone)]
struct Api {
    c: Client,
    base: String,
    /// The header that says who is calling.
    auth: (&'static str, String),
    org: Option<String>,
    worker_token: String,
}

impl Api {
    /// The developer key.
    fn new(env: &TestEnv) -> Self {
        Self {
            c: Client::new(),
            base: env.base_url.clone(),
            auth: ("authorization", format!("Bearer {DEV_KEY}")),
            org: None,
            worker_token: WORKER_TOKEN.into(),
        }
    }

    /// The same machine, another caller.
    fn as_caller(&self, header: &'static str, value: String) -> Self {
        Self { auth: (header, value), ..self.clone() }
    }

    /// An API token of this caller's with `scope`.
    async fn token(&self, scope: &str) -> Self {
        let (s, body) = self.post("/v1/api-tokens", json!({"name": scope, "scope": scope})).await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
        self.as_caller("authorization", format!("Bearer {}", body["token"].as_str().unwrap()))
    }

    fn dev(&self, method: Method, path: &str) -> RequestBuilder {
        let r = self.c.request(method, format!("{}{path}", self.base)).header(self.auth.0, self.auth.1.as_str());
        match &self.org {
            Some(o) => r.header("x-sidefleet-org", o.as_str()),
            None => r,
        }
    }

    fn worker(&self, path: &str) -> RequestBuilder {
        self.c.post(format!("{}{path}", self.base)).bearer_auth(&self.worker_token)
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let r = self.dev(Method::POST, path).json(&body).send().await.unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }

    /// `POST /v1/runs/:id/<what>` without a body.
    async fn act(&self, id: Uuid, what: &str) -> (StatusCode, Value) {
        let r = self.dev(Method::POST, &format!("/v1/runs/{id}/{what}")).send().await.unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }

    /// An action that must be accepted: the run it queued.
    async fn accepted(&self, id: Uuid, what: &str) -> Run {
        let (s, body) = self.act(id, what).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{what}: {body}");
        assert_eq!(body["status"], "queued");
        self.get_run(id_of(&body)).await
    }

    /// `POST /v1/runs/:id/review` with a JSON body, expecting 202.
    async fn review_with(&self, id: Uuid, body: Value) -> Run {
        let (s, resp) = self.post(&format!("/v1/runs/{id}/review"), body).await;
        assert_eq!(s, StatusCode::ACCEPTED, "review: {resp}");
        assert_eq!(resp["status"], "queued");
        self.get_run(id_of(&resp)).await
    }

    /// An action that must be refused: the status and the error.
    async fn refused(&self, id: Uuid, what: &str) -> (StatusCode, String) {
        let (s, body) = self.act(id, what).await;
        assert!(s.is_client_error(), "{what}: {s} {body}");
        (s, body["error"].as_str().unwrap_or_default().to_string())
    }

    /// "Fix this" answers 409 with `why`.
    async fn cannot_fix(&self, id: Uuid, why: &str) {
        assert_eq!(self.refused(id, "fix").await, (StatusCode::CONFLICT, why.to_string()));
    }

    /// "Review" answers 409.
    async fn cannot_review(&self, id: Uuid) {
        let (s, error) = self.refused(id, "review").await;
        assert_eq!(s, StatusCode::CONFLICT, "{error}");
    }

    async fn get_run(&self, id: Uuid) -> Run {
        self.dev(Method::GET, &format!("/v1/runs/{id}")).send().await.unwrap().json().await.unwrap()
    }

    async fn thread(&self, id: Uuid) -> Vec<Run> {
        self.dev(Method::GET, &format!("/v1/runs/{id}/thread")).send().await.unwrap().json().await.unwrap()
    }

    /// Register the machine.
    async fn register(&self) {
        let mut caps = Capabilities {
            repos: vec![RepoInfo { name: "r".into(), path: "/tmp/r".into(), id: String::new(), commands: vec![], last_commit_at: None }],
            ..Default::default()
        };
        caps.agents.claude = Some(ClaudeAgent::default());
        caps.agents.codex = Some(CodexAgent::default());
        let r = self
            .worker("/v1/worker/register")
            .json(&json!({"id": "w1", "display_name": "w1", "capabilities": caps, "active_runs": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    async fn claim(&self) -> Option<Run> {
        let r = self
            .worker("/v1/worker/claim")
            .json(&json!({"worker_id": "w1", "repos": ["r"], "busy_repos": [], "agents": ["claude", "codex"], "kinds": ["agent", "fork", "pr"]}))
            .send()
            .await
            .unwrap();
        match r.status() {
            StatusCode::NO_CONTENT => None,
            StatusCode::OK => Some(r.json().await.unwrap()),
            s => panic!("unexpected claim status {s}: {}", r.text().await.unwrap()),
        }
    }

    async fn finish(&self, id: Uuid, status: &str, result: Value) -> Run {
        let r = self
            .worker(&format!("/v1/worker/runs/{id}/finish?worker_id=w1"))
            .json(&json!({"status": status, "result": result}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        r.json().await.unwrap()
    }

    /// The machine takes the queued work run, starts a session and succeeds.
    async fn work(&self) -> Run {
        let run = self.claim().await.expect("a work run to claim");
        assert_eq!((run.agent, run.review_of), (Agent::Claude, None));
        let r = self
            .worker(&format!("/v1/worker/runs/{}/events?worker_id=w1", run.id))
            .json(&json!({"events": [{"kind": "agent_init", "payload": {"session_id": "s-claude"}}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        self.finish(run.id, "succeeded", json!({"result": "done"})).await
    }

    /// The machine takes the queued review and gives `verdict`.
    async fn review(&self, verdict: &str) -> Run {
        let run = self.claim().await.expect("a review to claim");
        assert_eq!(run.agent, Agent::Codex);
        assert!(run.review_of.is_some());
        self.finish(run.id, "succeeded", verdict_reply(verdict)).await
    }

    /// The thread's pull request run, queued and done.
    async fn pull_request(&self, root: Uuid) {
        let queued = self.accepted(root, "pr").await;
        let run = self.claim().await.expect("a pull request run to claim");
        assert_eq!((run.id, run.kind.as_str()), (queued.id, "pr"));
        self.finish(run.id, "succeeded", json!({"result": "opened"})).await;
    }

    /// A Claude Code task (`extra` on top of the plain one) that did its work: its id.
    async fn worked(&self, extra: Value) -> Uuid {
        let mut body = json!({"task": "add login", "agent": "claude", "model": "sonnet", "repo": "r"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let (s, body) = self.post("/v1/runs", body).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{body}");
        let id = id_of(&body);
        assert_eq!(self.work().await.id, id);
        id
    }

    /// Such a task, reviewed by hand with `verdict`: its id and the review's.
    async fn reviewed(&self, extra: Value, verdict: &str) -> (Uuid, Uuid) {
        let root = self.worked(extra).await;
        let queued = self.accepted(root, "review").await;
        let review = self.review(verdict).await;
        assert_eq!(review.id, queued.id);
        (root, review.id)
    }
}

fn id_of(body: &Value) -> Uuid {
    body["id"].as_str().unwrap().parse().unwrap()
}

fn verdict_reply(verdict: &str) -> Value {
    let block = json!({
        "verdict": verdict,
        "summary": "Login breaks on an empty name.",
        "reasons": ["Handle an empty name", "Add a test for it"],
        "checks": [{"name": "cargo clippy", "ok": true, "note": "clean"}, {"name": "cargo test", "ok": false, "note": "1 failed"}],
    });
    json!({"result": format!("Reviewed the diff.\n```json\n{block}\n```")})
}

/// A task with nothing left at its default. A Codex review of it runs with `plan`, since
/// only Claude Code can ask.
fn particular() -> Value {
    json!({"model": "opus", "effort": "high", "permission_mode": "ask", "failover": true})
}

/// A fix of a [`particular`] task runs as that task did, in its session.
fn assert_runs_like_the_work(fix: &Run) {
    assert_eq!((fix.kind.as_str(), fix.review_of), ("agent", None), "a fix is a work run");
    assert_eq!((fix.agent, fix.model.as_str(), fix.effort.as_deref()), (Agent::Claude, "opus", Some("high")));
    assert_eq!(fix.permission_mode.as_deref(), Some("ask"));
    assert!(fix.failover);
    assert_eq!(fix.pinned_worker_id.as_deref(), Some("w1"));
    assert_eq!(fix.resume_session_id.as_deref(), Some("s-claude"));
}

#[tokio::test]
async fn fix_sends_the_findings_back_to_the_agent_that_did_the_work() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;
    let (root, review) = api.reviewed(particular(), "fix").await;
    assert_eq!(api.get_run(review).await.permission_mode.as_deref(), Some("plan"), "not the mode the fix should get");

    let fix = api.accepted(review, "fix").await;
    assert_eq!(fix.status, RunStatus::Queued);
    assert_eq!(fix.parent_id, Some(root));
    assert_runs_like_the_work(&fix);
    assert_eq!(fix.created_by, None);
    assert_eq!(
        fix.task,
        "A review by Codex found problems with your last change. Fix them, then run the checks again.\n\n\
         Login breaks on an empty name.\n\n\
         - Handle an empty name\n\
         - Add a test for it\n\n\
         Checks that did not pass:\n\
         - cargo test: 1 failed"
    );

    // A second press does nothing while the fix waits, nor once it is done.
    api.cannot_fix(review, ALREADY_RAN).await;
    api.cannot_fix(root, ALREADY_RAN).await;
    let done = api.work().await;
    assert_eq!((done.id, done.worker_id.as_deref()), (fix.id, Some("w1")));
    api.cannot_fix(review, ALREADY_RAN).await;

    // The thread's review setting is off, so the fix isn't reviewed.
    assert_eq!(api.thread(root).await.len(), 3);
    assert!(api.claim().await.is_none());
    assert_eq!(api.get_run(root).await.review, None);

    env.teardown().await;
}

#[tokio::test]
async fn start_over_says_so_and_any_run_of_the_thread_may_be_named() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;
    let (root, _) = api.reviewed(json!({}), "start_over").await;

    let fix = api.accepted(root, "fix").await;
    assert_eq!((fix.parent_id, fix.agent, fix.review_of), (Some(root), Agent::Claude, None));
    assert!(
        fix.task.starts_with(
            "A review by Codex says this approach should be redone. Start again from the task's goal in this same worktree. \
             You may revert your earlier edits first."
        ),
        "{}",
        fix.task
    );
    assert!(fix.task.contains("\n- Handle an empty name\n- Add a test for it"), "{}", fix.task);

    env.teardown().await;
}

#[tokio::test]
async fn fix_needs_a_finished_review_that_found_something() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    for (status, result, why) in [
        ("succeeded", verdict_reply("ship"), NOTHING_TO_FIX),
        ("succeeded", json!({"result": "Looks fine to me."}), NO_VERDICT),
        ("failed", json!({"error": "crash"}), NO_VERDICT),
        ("stopped", json!({"reason": "stopped"}), NO_VERDICT),
    ] {
        let root = api.worked(json!({})).await;
        api.cannot_fix(root, "this thread has no review yet").await;

        let review = api.accepted(root, "review").await;
        api.cannot_fix(review.id, NO_VERDICT).await;
        assert_eq!(api.claim().await.expect("the review").id, review.id);
        api.cannot_fix(review.id, NO_VERDICT).await;

        api.finish(review.id, status, result).await;
        api.cannot_fix(review.id, why).await;
        api.cannot_fix(root, why).await;
        assert_eq!(api.thread(root).await.len(), 2);
    }

    let (s, error) = api.refused(Uuid::new_v4(), "fix").await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{error}");

    env.teardown().await;
}

#[tokio::test]
async fn fix_is_refused_once_anything_else_ran() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    // A reply, waiting or over.
    let (root, review) = api.reviewed(json!({}), "fix").await;
    let (s, reply) = api.post(&format!("/v1/runs/{root}/messages"), json!({"task": "leave it"})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{reply}");
    api.cannot_fix(review, ALREADY_RAN).await;
    let (s, stopped) = api.act(id_of(&reply), "stop").await;
    assert_eq!((s, stopped["status"].as_str()), (StatusCode::OK, Some("stopped")));
    api.cannot_fix(review, ALREADY_RAN).await;
    assert_eq!(api.thread(root).await.len(), 3);

    // A newer review: only that one's findings can be sent.
    let (root, older) = api.reviewed(json!({}), "fix").await;
    let newer = api.accepted(root, "review").await;
    api.cannot_fix(older, ALREADY_RAN).await;
    api.review("fix").await;
    api.cannot_fix(older, ALREADY_RAN).await;
    api.accepted(newer.id, "fix").await;
    assert_eq!(api.thread(root).await.len(), 4);

    env.teardown().await;
}

#[tokio::test]
async fn a_pull_request_after_the_review_does_not_block_a_fix_but_a_reply_does() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    let (root, review) = api.reviewed(json!({}), "fix").await;
    api.pull_request(root).await;
    let fix = api.accepted(review, "fix").await;
    assert_eq!((fix.agent, fix.review_of), (Agent::Claude, None));
    api.cannot_fix(review, ALREADY_RAN).await;
    assert_eq!(api.work().await.id, fix.id);

    let (root, review) = api.reviewed(json!({}), "fix").await;
    api.pull_request(root).await;
    let (s, reply) = api.post(&format!("/v1/runs/{root}/messages"), json!({"task": "leave it"})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{reply}");
    api.cannot_fix(review, ALREADY_RAN).await;

    env.teardown().await;
}

#[tokio::test]
async fn a_pull_request_before_the_review_does_not_change_how_the_fix_runs() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    let root = api.worked(particular()).await;
    api.pull_request(root).await;
    let review = api.accepted(root, "review").await;
    assert_eq!(review.review_of, Some(root));
    api.review("fix").await;

    assert_runs_like_the_work(&api.accepted(review.id, "fix").await);

    env.teardown().await;
}

#[tokio::test]
async fn a_double_tap_queues_one_fix() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;
    let (root, review) = api.reviewed(json!({}), "fix").await;

    let ((a, _), (b, _)) = tokio::join!(api.act(review, "fix"), api.act(review, "fix"));
    let mut statuses = [a.as_u16(), b.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [202, 409]);
    assert_eq!(api.thread(root).await.len(), 3);

    env.teardown().await;
}

#[tokio::test]
async fn with_auto_review_a_fix_is_reviewed_but_never_sent_back_by_itself() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    let root = api.worked(json!({"review": "auto"})).await;
    let first = api.review("fix").await;
    assert_eq!(first.review_of, Some(root));

    let fix = api.accepted(first.id, "fix").await;
    assert_eq!(api.work().await.id, fix.id);
    let second = api.review("fix").await;
    assert_eq!(second.review_of, Some(fix.id));

    // That review says fix again, and waits for a person.
    let thread = api.thread(root).await;
    assert_eq!(thread.iter().map(|r| r.id).collect::<Vec<_>>(), [root, first.id, fix.id, second.id]);
    assert!(api.claim().await.is_none());

    let again = api.accepted(root, "fix").await;
    assert_eq!((again.agent, again.review_of), (Agent::Claude, None));

    env.teardown().await;
}

#[tokio::test]
async fn review_works_with_review_off_and_again_after_a_review_and_a_fix() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;
    let r = api.dev(Method::PUT, "/v1/project-settings").json(&json!({"repo": "r", "review": "off"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Not while the task waits or runs.
    let (s, body) = api.post("/v1/runs", json!({"task": "add login", "agent": "claude", "model": "sonnet", "repo": "r"})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    let root = id_of(&body);
    api.cannot_review(root).await;
    api.claim().await.expect("the task");
    api.cannot_review(root).await;
    api.finish(root, "succeeded", json!({"result": "done"})).await;

    // Once it has finished, and not twice at once.
    let first = api.accepted(root, "review").await;
    assert_eq!((first.agent, first.review_of), (Agent::Codex, Some(root)));
    api.cannot_review(root).await;
    api.review("ship").await;

    // Again, of the same work.
    let second = api.accepted(root, "review").await;
    assert_eq!(second.review_of, Some(root));
    api.review("fix").await;

    // And after the fix, of the fix.
    let fix = api.accepted(second.id, "fix").await;
    api.cannot_review(root).await;
    assert_eq!(api.claim().await.expect("the fix").id, fix.id);
    api.cannot_review(root).await;
    api.finish(fix.id, "succeeded", json!({"result": "fixed"})).await;
    let third = api.accepted(root, "review").await;
    assert_eq!(third.review_of, Some(fix.id));
    api.review("ship").await;

    // None of it turned review on.
    assert_eq!(api.get_run(root).await.review, None);

    env.teardown().await;
}

#[tokio::test]
async fn reviews_stop_at_the_cap_and_the_last_one_can_still_be_fixed() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    let (root, _) = api.reviewed(json!({}), "fix").await;
    for _ in 1..MAX_REVIEWS {
        api.accepted(root, "review").await;
        api.review("fix").await;
    }
    api.cannot_review(root).await;

    let fix = api.accepted(root, "fix").await;
    assert_eq!(api.work().await.id, fix.id);
    api.cannot_review(root).await;
    assert_eq!(api.thread(root).await.len(), MAX_REVIEWS + 2);

    env.teardown().await;
}

#[tokio::test]
async fn api_tokens_need_the_tasks_scope_and_full_for_a_full_access_thread() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;
    let (read, tasks, full) = (api.token("read").await, api.token("tasks").await, api.token("full").await);

    let (root, review) = api.reviewed(json!({"permission_mode": "bypassPermissions"}), "fix").await;
    for what in ["fix", "review"] {
        let (s, error) = tasks.refused(review, what).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{what}: {error}");
        assert!(error.contains("full access"), "{what}: {error}");
    }
    assert_eq!(api.thread(root).await.len(), 2);
    let fix = full.accepted(review, "fix").await;
    assert_eq!(fix.permission_mode.as_deref(), Some("bypassPermissions"));
    api.work().await;

    let (_, review) = api.reviewed(json!({}), "fix").await;
    assert_eq!(read.refused(review, "fix").await.0, StatusCode::FORBIDDEN);
    tasks.accepted(review, "fix").await;

    env.teardown().await;
}

#[tokio::test]
async fn only_the_threads_owner_within_the_plans_run_limit() {
    let env = TestEnv::start_hosted().await;
    let dev_key = Api::new(&env);
    let mut alice = dev_key.as_caller("cookie", format!("sf_session={}", env.github_login("alice").await));
    let mut bob = dev_key.as_caller("cookie", format!("sf_session={}", env.github_login("bob").await));

    // A team of two on the free plan (two runs at once), with Alice's machine.
    let (s, team) = alice.post("/v1/orgs", json!({"name": "team"})).await;
    assert_eq!(s, StatusCode::CREATED, "{team}");
    let org = team["id"].as_str().unwrap().to_string();
    alice.org = Some(org.clone());
    bob.org = Some(org.clone());
    let (s, body) = alice.post(&format!("/v1/orgs/{org}/members"), json!({"login": "bob", "role": "member"})).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, token) = alice.post(&format!("/v1/orgs/{org}/tokens"), json!({"name": "w1"})).await;
    assert_eq!(s, StatusCode::CREATED, "{token}");
    alice.worker_token = token["token"].as_str().unwrap().to_string();
    alice.register().await;

    let (root, review) = alice.reviewed(json!({}), "fix").await;
    for what in ["fix", "review"] {
        assert_eq!(bob.refused(review, what).await.0, StatusCode::FORBIDDEN, "a teammate: {what}");
        assert_eq!(dev_key.refused(review, what).await.0, StatusCode::NOT_FOUND, "another org: {what}");
    }

    // Two tasks no machine has the repo for use up the plan.
    let mut waiting = Vec::new();
    for _ in 0..2 {
        let (s, body) = alice.post("/v1/runs", json!({"task": "wait", "agent": "claude", "model": "sonnet", "repo": "elsewhere"})).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{body}");
        waiting.push(id_of(&body));
    }
    for what in ["fix", "review"] {
        let (s, error) = alice.refused(review, what).await;
        assert_eq!(s, StatusCode::PAYMENT_REQUIRED, "{what}: {error}");
    }
    assert_eq!(alice.thread(root).await.len(), 2);

    // With room again, the fix is Alice's.
    let (s, body) = alice.act(waiting[0], "stop").await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let me: Value = alice.dev(Method::GET, "/v1/me").send().await.unwrap().json().await.unwrap();
    let fix = alice.accepted(review, "fix").await;
    assert_eq!(fix.created_by, Some(id_of(&me["user"])));

    env.teardown().await;
}

#[tokio::test]
async fn manual_review_focus_note_reaches_the_prompt_and_respects_the_limit() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    let root = api.worked(json!({})).await;

    // Manual review with a focus note includes it in the review run's task.
    let focused = api.review_with(root, json!({"focus": "focus on the migration"})).await;
    assert_eq!((focused.agent, focused.review_of), (Agent::Codex, Some(root)));
    assert!(focused.task.contains(FOCUS_INTRO), "{}", focused.task);
    assert!(focused.task.contains("focus on the migration"), "{}", focused.task);
    assert!(focused.task.contains("Still check the criteria, but look hardest there."), "{}", focused.task);
    api.review("ship").await;

    // A JSON body without focus leaves the focus paragraph out.
    let plain = api.review_with(root, json!({})).await;
    assert_eq!(plain.review_of, Some(root));
    assert!(!plain.task.contains(FOCUS_INTRO), "{}", plain.task);
    api.review("ship").await;

    // Whitespace-only focus counts as none.
    let blank = api.review_with(root, json!({"focus": "   \n\t  "})).await;
    assert_eq!(blank.review_of, Some(root));
    assert!(!blank.task.contains(FOCUS_INTRO), "{}", blank.task);
    api.review("ship").await;

    // Explicit agent and focus work together, collapsing runs of whitespace.
    let named = api
        .review_with(root, json!({"agent": "codex", "focus": "  check the\n\nrollback   path  "}))
        .await;
    assert_eq!((named.agent, named.review_of), (Agent::Codex, Some(root)));
    assert!(named.task.contains(FOCUS_INTRO), "{}", named.task);
    assert!(named.task.contains("> check the rollback path"), "{}", named.task);
    api.review("ship").await;

    // Over 1000 characters gives 400 and queues nothing.
    let fresh = api.worked(json!({})).await;
    let over = "x".repeat(MAX_FOCUS_CHARS + 1);
    let (s, body) = api.post(&format!("/v1/runs/{fresh}/review"), json!({"focus": over})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"].as_str(),
        Some("the focus note is too long (1001 characters; the limit is 1000)")
    );
    assert_eq!(api.thread(fresh).await.len(), 1);
    assert!(api.claim().await.is_none());

    env.teardown().await;
}

#[tokio::test]
async fn automatic_review_has_no_focus() {
    let env = TestEnv::start().await;
    let api = Api::new(&env);
    api.register().await;

    let root = api.worked(json!({"review": "auto"})).await;
    let auto_review = api.review("ship").await;
    assert_eq!(auto_review.review_of, Some(root));
    assert!(!auto_review.task.contains(FOCUS_INTRO), "{}", auto_review.task);
    assert!(!auto_review.task.contains("Still check the criteria"), "{}", auto_review.task);

    env.teardown().await;
}
