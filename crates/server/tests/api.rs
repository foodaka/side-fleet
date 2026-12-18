//! Control plane integration tests: lifecycle transitions, event ordering and
//! SSE replay, stop semantics, redaction. Needs Postgres (docker compose up -d).

use std::time::Duration;

use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};
use sidefleet_core::{Agent, Capabilities, RepoInfo, Run, RunControl, RunEvent, RunStatus, RunSummary};
use futures::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Api {
    c: Client,
    base: String,
}

impl Api {
    fn new(base: &str) -> Self {
        Self { c: Client::new(), base: base.to_string() }
    }
    fn dev(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.c.request(method, format!("{}{}", self.base, path)).bearer_auth(DEV_KEY)
    }
    fn worker(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.c.request(method, format!("{}{}", self.base, path)).bearer_auth(WORKER_TOKEN)
    }
    async fn create_run(&self, task: &str, repo: &str) -> (StatusCode, Value) {
        let r = self
            .dev(reqwest::Method::POST, "/v1/runs")
            .json(&json!({"task": task, "model": "claude-sonnet-5-5", "repo": repo}))
            .send()
            .await
            .unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn get_run(&self, id: Uuid) -> Run {
        self.dev(reqwest::Method::GET, &format!("/v1/runs/{id}")).send().await.unwrap().json().await.unwrap()
    }
    async fn stop(&self, id: Uuid) -> Run {
        self.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/stop")).send().await.unwrap().json().await.unwrap()
    }
    async fn register(&self, id: &str, repos: &[&str]) {
        let caps = Capabilities {
            repos: repos.iter().map(|r| RepoInfo { name: r.to_string(), path: format!("/tmp/{r}"), id: String::new(), commands: vec![], last_commit_at: None }).collect(),
            ..Default::default()
        };
        let r = self
            .worker(reqwest::Method::POST, "/v1/worker/register")
            .json(&json!({"id": id, "display_name": id, "capabilities": caps, "active_runs": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    async fn claim(&self, worker: &str, repos: &[&str]) -> Option<Run> {
        let r = self
            .worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": worker, "repos": repos, "busy_repos": []}))
            .send()
            .await
            .unwrap();
        match r.status() {
            StatusCode::NO_CONTENT => None,
            StatusCode::OK => Some(r.json().await.unwrap()),
            s => panic!("unexpected claim status {s}: {}", r.text().await.unwrap()),
        }
    }
    async fn post_events(&self, worker: &str, id: Uuid, events: Value) -> (StatusCode, Option<RunControl>) {
        let r = self
            .worker(reqwest::Method::POST, &format!("/v1/worker/runs/{id}/events?worker_id={worker}"))
            .json(&json!({"events": events}))
            .send()
            .await
            .unwrap();
        let s = r.status();
        if s == StatusCode::OK {
            (s, Some(r.json().await.unwrap()))
        } else {
            (s, None)
        }
    }
    async fn finish(&self, worker: &str, id: Uuid, status: &str, result: Value) -> (StatusCode, Value) {
        let r = self
            .worker(reqwest::Method::POST, &format!("/v1/worker/runs/{id}/finish?worker_id={worker}"))
            .json(&json!({"status": status, "result": result}))
            .send()
            .await
            .unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn control(&self, id: Uuid) -> RunControl {
        self.worker(reqwest::Method::GET, &format!("/v1/worker/runs/{id}/control"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

/// Minimal SSE client: yields (event name, id, data) frames.
struct Sse {
    stream: std::pin::Pin<Box<dyn futures::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>,
    buf: String,
}

impl Sse {
    async fn open(api: &Api, id: Uuid, last_event_id: Option<i64>) -> Sse {
        let mut req = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id}/events"));
        if let Some(l) = last_event_id {
            req = req.header("Last-Event-ID", l.to_string());
        }
        let r = req.send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert!(r.headers().get("content-type").unwrap().to_str().unwrap().starts_with("text/event-stream"));
        Sse { stream: Box::pin(r.bytes_stream()), buf: String::new() }
    }

    /// Next frame within `timeout`, or None if the stream ended / timed out.
    async fn next(&mut self, timeout: Duration) -> Option<(String, Option<i64>, String)> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(idx) = self.buf.find("\n\n") {
                let chunk = self.buf[..idx].to_string();
                self.buf = self.buf[idx + 2..].to_string();
                let mut name = "message".to_string();
                let mut id = None;
                let mut data = String::new();
                for line in chunk.lines() {
                    if let Some(v) = line.strip_prefix("event:") {
                        name = v.trim().to_string();
                    } else if let Some(v) = line.strip_prefix("id:") {
                        id = v.trim().parse().ok();
                    } else if let Some(v) = line.strip_prefix("data:") {
                        data.push_str(v.trim());
                    } else if line.starts_with(':') {
                        // comment / keep-alive
                    }
                }
                if chunk.starts_with(':') && data.is_empty() {
                    continue;
                }
                return Some((name, id, data));
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match tokio::time::timeout(remaining, self.stream.next()).await {
                Ok(Some(Ok(bytes))) => self.buf.push_str(&String::from_utf8_lossy(&bytes)),
                Ok(Some(Err(_))) | Ok(None) => return None,
                Err(_) => return None,
            }
        }
    }

    async fn next_event(&mut self, timeout: Duration) -> Option<RunEvent> {
        loop {
            let (name, _, data) = self.next(timeout).await?;
            if name == "end" {
                return None;
            }
            if let Ok(ev) = serde_json::from_str::<RunEvent>(&data) {
                return Some(ev);
            }
        }
    }
}

#[tokio::test]
async fn auth_is_required_for_both_audiences() {
    let env = TestEnv::start().await;
    let c = Client::new();
    let r = c.get(format!("{}/v1/workers", env.base_url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let r = c.get(format!("{}/v1/workers", env.base_url)).bearer_auth(WORKER_TOKEN).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "worker token must not open the developer API");
    let r = c.post(format!("{}/v1/worker/claim", env.base_url)).bearer_auth(DEV_KEY).json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "dev key must not open the worker API");
    let r = c.get(format!("{}/", env.base_url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["cache-control"], "no-cache");
    let html = r.text().await.unwrap();
    assert!(html.contains("<title>Sidefleet</title>"), "{html}");
    // The embedded app's hashed assets are served with a long cache and compressed.
    let asset = html
        .split('"')
        .find(|s| s.contains("_app/immutable/") && s.ends_with(".js"))
        .expect("page references a built script")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string();
    let r = c.get(format!("{}/{asset}", env.base_url)).header("accept-encoding", "gzip").send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK, "{asset}");
    assert!(r.headers()["content-type"].to_str().unwrap().contains("javascript"));
    assert!(r.headers()["cache-control"].to_str().unwrap().contains("immutable"));
    let r = c.get(format!("{}/_app/immutable/nope.js", env.base_url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    env.teardown().await;
}

#[tokio::test]
async fn run_lifecycle_transitions() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);

    // Validation.
    let (s, body) = api.create_run("", "repo-a").await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "x", "model": "gpt-9", "repo": "repo-a"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // queued
    let (s, body) = api.create_run("say hi", "repo-a").await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["status"], "queued");
    let run = api.get_run(id).await;
    assert_eq!(run.status, RunStatus::Queued);
    assert!(run.worker_id.is_none() && run.started_at.is_none());

    // A worker without that repo cannot claim it.
    api.register("w1", &["other"]).await;
    assert!(api.claim("w1", &["other"]).await.is_none());
    // Unknown worker cannot claim.
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": "ghost", "repos": ["repo-a"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    // running
    api.register("w2", &["repo-a"]).await;
    let claimed = api.claim("w2", &["repo-a"]).await.expect("claimed");
    assert_eq!(claimed.id, id);
    assert_eq!(claimed.status, RunStatus::Running);
    assert_eq!(claimed.worker_id.as_deref(), Some("w2"));
    assert!(claimed.started_at.is_some());
    assert!(api.claim("w2", &["repo-a"]).await.is_none(), "claimed twice");

    // Another worker cannot post events or finish it.
    let (s, _) = api.post_events("w1", id, json!([{"kind": "assistant_text", "payload": {"text": "hi"}}])).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = api.finish("w1", id, "succeeded", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // Non-terminal finish status is rejected.
    let (s, _) = api.finish("w2", id, "running", json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // succeeded
    let (s, ctl) = api.post_events("w2", id, json!([{"kind": "assistant_text", "payload": {"text": "hi"}}])).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!ctl.unwrap().stop_requested);
    let (s, body) = api.finish("w2", id, "succeeded", json!({"result": "done", "cost": 0.01})).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let run = api.get_run(id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert!(run.finished_at.is_some());
    assert_eq!(run.result.unwrap()["result"], "done");

    // Terminal runs ignore further events, finishes and stops.
    let (s, ctl) = api.post_events("w2", id, json!([{"kind": "assistant_text", "payload": {"text": "late"}}])).await;
    assert_eq!(s, StatusCode::OK);
    assert!(ctl.unwrap().stop_requested, "late events get told to stop");
    let (s, body) = api.finish("w2", id, "failed", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["status"], "succeeded");
    assert_eq!(api.stop(id).await.status, RunStatus::Succeeded);

    // queued -> stopped directly.
    let (_, body) = api.create_run("never runs", "repo-a").await;
    let id2: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    let stopped = api.stop(id2).await;
    assert_eq!(stopped.status, RunStatus::Stopped);
    assert!(stopped.finished_at.is_some());
    assert!(api.claim("w2", &["repo-a"]).await.is_none(), "stopped run must not be claimable");

    // failed
    let (_, body) = api.create_run("will fail", "repo-a").await;
    let id3: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w2", &["repo-a"]).await.unwrap();
    api.finish("w2", id3, "failed", json!({"error": "boom"})).await;
    let run = api.get_run(id3).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.result.unwrap()["error"], "boom");

    // The events table recorded every transition in order.
    let evs: Vec<RunEvent> = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap();
    let kinds: Vec<(i64, String)> = evs.iter().map(|e| (e.seq, format!("{}:{}", e.kind, e.payload["status"].as_str().unwrap_or("-")))).collect();
    assert_eq!(
        kinds,
        vec![
            (0, "status:queued".into()),
            (1, "status:running".into()),
            (2, "assistant_text:-".into()),
            (3, "status:succeeded".into()),
        ]
    );

    // Workers list shows the registered workers with their repos.
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws.len(), 2);
    let w2 = ws.iter().find(|w| w["id"] == "w2").unwrap();
    assert_eq!(w2["capabilities"]["repos"][0]["name"], "repo-a");
    assert_eq!(w2["online"], true);

    env.teardown().await;
}

#[tokio::test]
async fn event_ordering_and_sse_replay() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("stream me", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();

    // Subscriber connected before anything happens sees queued immediately, then live events.
    let mut live = Sse::open(&api, id, None).await;
    let first = live.next_event(Duration::from_secs(2)).await.unwrap();
    assert_eq!((first.seq, first.kind.as_str(), first.payload["status"].as_str()), (0, "status", Some("queued")));

    api.claim("w", &["r"]).await.unwrap();
    let ev = live.next_event(Duration::from_secs(1)).await.unwrap();
    assert_eq!((ev.seq, ev.payload["status"].as_str()), (1, Some("running")));

    // Two batches, posted before anyone replays, must come back in order with consecutive seqs.
    api.post_events("w", id, json!([
        {"kind": "assistant_text", "payload": {"text": "one"}},
        {"kind": "tool_use", "payload": {"id": "t1", "name": "Bash", "summary": "ls"}},
    ])).await;
    api.post_events("w", id, json!([
        {"kind": "tool_result", "payload": {"tool_use_id": "t1", "content": "a\nb", "is_error": false}},
    ])).await;

    // Live subscriber gets them within a second each.
    for expected in [(2, "assistant_text"), (3, "tool_use"), (4, "tool_result")] {
        let t0 = std::time::Instant::now();
        let ev = live.next_event(Duration::from_secs(1)).await.expect("live event");
        assert!(t0.elapsed() < Duration::from_secs(1));
        assert_eq!((ev.seq, ev.kind.as_str()), expected);
    }

    // Replay from 0 for a fresh subscriber: everything so far, in order.
    let mut replay = Sse::open(&api, id, None).await;
    let mut seqs = Vec::new();
    for _ in 0..5 {
        let ev = replay.next_event(Duration::from_secs(2)).await.expect("replayed event");
        seqs.push(ev.seq);
    }
    assert_eq!(seqs, vec![0, 1, 2, 3, 4]);

    // Resume with Last-Event-ID: only newer events.
    let mut resume = Sse::open(&api, id, Some(2)).await;
    let ev = resume.next_event(Duration::from_secs(2)).await.unwrap();
    assert_eq!(ev.seq, 3);
    let ev = resume.next_event(Duration::from_secs(2)).await.unwrap();
    assert_eq!(ev.seq, 4);

    // A late event reaches all three open streams, then finishing ends them.
    api.post_events("w", id, json!([{"kind": "assistant_text", "payload": {"text": "late"}}])).await;
    for s in [&mut live, &mut replay, &mut resume] {
        let ev = s.next_event(Duration::from_secs(1)).await.unwrap();
        assert_eq!((ev.seq, ev.payload["text"].as_str()), (5, Some("late")));
    }
    api.finish("w", id, "succeeded", json!({"result": "ok"})).await;
    for s in [&mut live, &mut replay, &mut resume] {
        let ev = s.next_event(Duration::from_secs(1)).await.unwrap();
        assert_eq!((ev.seq, ev.payload["status"].as_str()), (6, Some("succeeded")));
        assert!(s.next_event(Duration::from_secs(2)).await.is_none(), "stream must end after terminal status");
    }

    // A subscriber to a finished run gets the full history and an immediate end.
    let mut after = Sse::open(&api, id, None).await;
    let mut n = 0;
    while after.next_event(Duration::from_secs(2)).await.is_some() {
        n += 1;
    }
    assert_eq!(n, 7);

    env.teardown().await;
}

#[tokio::test]
async fn live_text_reaches_subscribers_redacted_and_is_never_stored() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("stream me", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    let live = |worker: &str, text: &str| {
        api.worker(reqwest::Method::POST, &format!("/v1/worker/runs/{id}/live?worker_id={worker}")).json(&json!({"text": text})).send()
    };

    // Nobody is watching: accepted and dropped.
    assert_eq!(live("w", "unseen ").await.unwrap().status(), StatusCode::NO_CONTENT);

    let mut sse = Sse::open(&api, id, None).await;
    for _ in 0..2 {
        sse.next_event(Duration::from_secs(1)).await.unwrap(); // queued, running
    }
    assert_eq!(live("other", "not yours ").await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(live("w", "Using token=abcdefgh12345 now ").await.unwrap().status(), StatusCode::NO_CONTENT);
    let (name, frame_id, data) = sse.next(Duration::from_secs(1)).await.unwrap();
    assert_eq!((name.as_str(), frame_id), ("assistant_live", None), "no id, so a resume never skips stored events");
    let v: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(v["kind"], "assistant_live");
    assert_eq!(v["run_id"], id.to_string());
    assert_eq!(v["payload"]["text"], "Using token=[REDACTED] now ");

    // The stored message follows in order; the live text was never an event.
    api.post_events("w", id, json!([{"kind": "assistant_text", "payload": {"text": "Using it now."}}])).await;
    let ev = sse.next_event(Duration::from_secs(1)).await.unwrap();
    assert_eq!((ev.seq, ev.kind.as_str()), (2, "assistant_text"));
    let stored = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap();
    assert!(stored.iter().all(|e| e.kind != "assistant_live"), "{stored:?}");

    let too_long = "x".repeat(2 * sidefleet_core::LIVE_TEXT_MAX_BYTES + 1);
    assert_eq!(live("w", &too_long).await.unwrap().status(), StatusCode::PAYLOAD_TOO_LARGE);
    env.teardown().await;
}

#[tokio::test]
async fn stop_while_running_is_signalled_to_the_worker() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("long task", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    assert!(!api.control(id).await.stop_requested);

    let mut sse = Sse::open(&api, id, None).await;
    sse.next_event(Duration::from_secs(1)).await.unwrap(); // queued
    sse.next_event(Duration::from_secs(1)).await.unwrap(); // running

    let run = api.stop(id).await;
    assert_eq!(run.status, RunStatus::Running, "running run stays running until the worker confirms");
    assert!(run.stop_requested);
    let ev = sse.next_event(Duration::from_secs(1)).await.unwrap();
    assert_eq!(ev.kind, "stop_requested");

    // Worker learns about it from the control endpoint and from its next event post.
    assert!(api.control(id).await.stop_requested);
    let (_, ctl) = api.post_events("w", id, json!([{"kind": "stderr", "payload": {"text": "killing"}}])).await;
    assert!(ctl.unwrap().stop_requested);

    // A second stop is idempotent and adds no event.
    api.stop(id).await;
    let (_, _) = api.finish("w", id, "stopped", json!({"reason": "killed"})).await;
    let run = api.get_run(id).await;
    assert_eq!(run.status, RunStatus::Stopped);
    let kinds: Vec<String> = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap().into_iter().map(|e| e.kind).collect();
    assert_eq!(kinds, vec!["status", "status", "stop_requested", "stderr", "status"]);

    env.teardown().await;
}

#[tokio::test]
async fn a_stop_the_worker_never_acts_on_is_finished_here() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("long task", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", id, json!([{"kind": "agent_init", "payload": {"model": "m", "session_id": "sess"}}])).await;
    // The thread's next message waits behind the running turn.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/messages")).json(&json!({"task": "and then?"})).send().await.unwrap();
    let next: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();

    // The worker is still heart-beating but is stuck: it never finishes.
    api.stop(id).await;
    let stop_unresponsive = || sidefleet_server::db::stop_unresponsive_runs(&env.pool, 60);
    assert!(stop_unresponsive().await.unwrap().is_empty(), "the worker gets a minute to act on it");
    assert_eq!(api.get_run(id).await.status, RunStatus::Running);
    assert!(api.claim("w", &["r"]).await.is_none());

    sqlx::query("UPDATE runs SET stop_requested_at = now() - interval '2 minutes' WHERE id = $1").bind(id).execute(&env.pool).await.unwrap();
    assert_eq!(stop_unresponsive().await.unwrap().len(), 1);
    assert_eq!(api.get_run(id).await.status, RunStatus::Stopped);
    assert_eq!(api.claim("w", &["r"]).await.unwrap().id, next);

    // When the worker comes unstuck, its finish changes nothing.
    api.finish("w", id, "succeeded", json!({})).await;
    assert_eq!(api.get_run(id).await.status, RunStatus::Stopped);

    env.teardown().await;
}

#[tokio::test]
async fn the_heartbeat_names_runs_that_are_over_here_so_the_worker_frees_them() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("long task", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    let beat = || async {
        let r = api.worker(reqwest::Method::POST, "/v1/worker/heartbeat").json(&json!({"id": "w", "capabilities": {}, "active_runs": [id]})).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        r.json::<Value>().await.unwrap()
    };
    let b = beat().await;
    assert_eq!(b["accepts_gzip"], true);
    assert!(b.get("finished_runs").is_none(), "nothing to end while it runs: {b}");

    // Stopped on the page while the worker was stuck: the server ended it after a minute.
    api.stop(id).await;
    sqlx::query("UPDATE runs SET stop_requested_at = now() - interval '2 minutes' WHERE id = $1").bind(id).execute(&env.pool).await.unwrap();
    sidefleet_server::db::stop_unresponsive_runs(&env.pool, 60).await.unwrap();
    assert_eq!(beat().await["finished_runs"], json!([id]));

    env.teardown().await;
}

#[tokio::test]
async fn slash_commands_stay_out_of_the_machine_list_and_come_per_repo() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let caps = json!({
        "agents": { "claude": { "version": "2", "signed_in": true, "commands": [
            { "name": "review", "description": "Review the diff" },
            { "name": "deploy", "description": "The machine's deploy" },
        ] } },
        "repos": [
            { "name": "web", "path": "/tmp/web", "id": "github.com/o/web", "commands": [{ "name": "deploy", "description": "Ship web", "argument_hint": "[env]" }] },
            { "name": "api", "path": "/tmp/api", "id": "github.com/o/api" },
        ],
    });
    let r = api.worker(reqwest::Method::POST, "/v1/worker/register").json(&json!({"id": "w", "display_name": "w", "capabilities": caps, "active_runs": []})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    let list: Value = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    let w = &list[0]["capabilities"];
    assert!(w["agents"]["claude"].get("commands").is_none(), "polled list carries no commands: {w}");
    assert!(w["repos"][0].get("commands").is_none());
    assert_eq!(w["agents"]["claude"]["version"], "2");

    let get = |q: &'static str| {
        let api = &api;
        async move { api.dev(reqwest::Method::GET, &format!("/v1/workers/w/commands{q}")).send().await.unwrap().json::<Value>().await.unwrap() }
    };
    // The project's own come first and win a clash of names.
    assert_eq!(
        get("?repo=github.com/o/web").await,
        json!([{ "name": "deploy", "description": "Ship web", "argument_hint": "[env]" }, { "name": "review", "description": "Review the diff" }])
    );
    let names = |v: Value| v.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(get("?repo=web").await), ["deploy", "review"], "by folder name too");
    assert_eq!(names(get("").await), ["review", "deploy"]);
    assert_eq!(names(get("?repo=api").await), ["review", "deploy"]);
    let r = api.dev(reqwest::Method::GET, "/v1/workers/nope/commands").send().await.unwrap();
    assert!(r.status().is_client_error());

    // Heartbeats leave the machine's commands out until they change; the stored ones stay.
    let beat = |caps: Value| {
        let api = &api;
        async move {
            let r = api.worker(reqwest::Method::POST, "/v1/worker/heartbeat").json(&json!({"id": "w", "capabilities": caps, "active_runs": []})).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }
    };
    beat(json!({ "agents": { "claude": { "version": "2", "signed_in": true } }, "repos": [] })).await;
    assert_eq!(names(get("").await), ["review", "deploy"]);
    beat(json!({ "agents": { "claude": { "version": "2", "signed_in": true, "commands": [{ "name": "qa" }] } }, "repos": [] })).await;
    assert_eq!(names(get("").await), ["qa"]);
    // Claude Code gone: nothing to keep.
    beat(json!({ "agents": {}, "repos": [] })).await;
    assert_eq!(names(get("").await), Vec::<String>::new());

    env.teardown().await;
}

#[tokio::test]
async fn worker_posts_may_be_gzipped_and_count_against_the_limit_unzipped() {
    use std::io::Write;
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("task", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    let gzip = |bytes: &[u8]| {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(bytes).unwrap();
        enc.finish().unwrap()
    };
    let post = |body: Vec<u8>| {
        api.worker(reqwest::Method::POST, &format!("/v1/worker/runs/{id}/events?worker_id=w"))
            .header("content-type", "application/json")
            .header("content-encoding", "gzip")
            .body(body)
            .send()
    };

    let events = json!({"events": [{"kind": "assistant_text", "payload": {"text": "it reads ../../etc/shadow"}}]});
    assert_eq!(post(gzip(events.to_string().as_bytes())).await.unwrap().status(), StatusCode::OK);
    let evs = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap();
    assert_eq!(evs.last().unwrap().payload["text"], "it reads ../../etc/shadow");

    // A small upload that unzips past the limit is refused, not unpacked.
    let bomb = gzip(&vec![b' '; sidefleet_server::routes::MAX_EVENTS_BODY_BYTES + 1]);
    assert!(bomb.len() < 1024 * 1024);
    assert_eq!(post(bomb).await.unwrap().status(), StatusCode::PAYLOAD_TOO_LARGE);

    env.teardown().await;
}

#[tokio::test]
async fn control_plane_redacts_secrets_in_stored_payloads() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let (_, body) = api.create_run("leak", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", id, json!([
        {"kind": "tool_use", "payload": {"name": "Bash", "summary": "curl -H 'Authorization: Bearer sk-ant-abcdefghijklmnopqrstuvwxyz' x"}},
        {"kind": "tool_result", "payload": {"content": "GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz1234", "api_key": "whatever"}},
    ])).await;
    api.finish("w", id, "succeeded", json!({"result": "token=abcdefghijkl done"})).await;
    let evs = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap();
    let all = serde_json::to_string(&evs).unwrap();
    assert!(!all.contains("sk-ant-abc"), "{all}");
    assert!(!all.contains("ghp_abc"), "{all}");
    assert!(!all.contains("whatever"), "{all}");
    let run = api.get_run(id).await;
    assert!(!run.result.unwrap().to_string().contains("abcdefghijkl"));
    env.teardown().await;
}


#[tokio::test]
async fn the_runs_list_says_what_a_thread_runs_with_now() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "first", "model": "claude-haiku-5-5", "repo": "r", "effort": "high"}))
        .send()
        .await
        .unwrap();
    let root: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    api.claim("w1", &["r"]).await.unwrap();
    api.post_events("w1", root, json!([{"kind": "agent_init", "payload": {"model": "claude-haiku-5-5", "session_id": "sess-abc"}}])).await;
    api.finish("w1", root, "succeeded", json!({"result": "ok"})).await;

    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{root}/messages"))
        .json(&json!({"task": "again", "model": "claude-sonnet-5-5", "effort": ""}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);

    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    let thread = list.iter().find(|s| s.run.id == root).unwrap();
    assert_eq!(thread.run.model, "claude-haiku-5-5", "the summary's own fields stay the first message's");
    assert_eq!(thread.latest_model, "claude-sonnet-5-5");
    assert_eq!(thread.latest_effort, None);
    assert_eq!(thread.latest_worker_id.as_deref(), Some("w1"), "a queued message keeps the last machine");

    env.teardown().await;
}

#[tokio::test]
async fn follow_ups_resume_the_session_on_the_same_worker() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    api.register("w2", &["r"]).await;

    // Root run with an explicit permission mode.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "first", "model": "claude-haiku-5-5", "repo": "r", "permission_mode": "bypassPermissions", "effort": "high"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let root: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.get_run(root).await.permission_mode.as_deref(), Some("bypassPermissions"));
    assert_eq!(api.get_run(root).await.effort.as_deref(), Some("high"));
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r", "effort": "minimal"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "an effort Claude Code doesn't take is rejected");
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r", "permission_mode": "sudo"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "unknown permission mode rejected");

    let claimed = api.claim("w1", &["r"]).await.unwrap();
    assert_eq!(claimed.id, root);
    api.post_events("w1", root, json!([
        {"kind": "agent_init", "payload": {"model": "claude-haiku-5-5", "session_id": "sess-abc"}},
        {"kind": "assistant_text", "payload": {"text": "hello"}},
    ])).await;
    assert_eq!(api.get_run(root).await.session_id.as_deref(), Some("sess-abc"), "session id captured from agent_init");
    api.finish("w1", root, "succeeded", json!({"result": "hello"})).await;

    // Follow-up: resumes sess-abc, pinned to w1, inherits model/repo/permissions.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{root}/messages")).json(&json!({"task": "and then?"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let f1: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let f1run = api.get_run(f1).await;
    assert_eq!(f1run.parent_id, Some(root));
    assert_eq!(f1run.resume_session_id.as_deref(), Some("sess-abc"));
    assert_eq!(f1run.pinned_worker_id.as_deref(), Some("w1"));
    assert_eq!(f1run.model, "claude-haiku-5-5");
    assert_eq!(f1run.repo, "r");
    assert_eq!(f1run.permission_mode.as_deref(), Some("bypassPermissions"));
    assert_eq!(f1run.effort.as_deref(), Some("high"));

    // Another worker with the repo must not get it; the pinned one does.
    assert!(api.claim("w2", &["r"]).await.is_none(), "follow-up leaked to a worker without the session");
    let c = api.claim("w1", &["r"]).await.expect("pinned worker claims the follow-up");
    assert_eq!(c.id, f1);

    api.post_events("w1", f1, json!([{"kind": "result", "payload": {"subtype": "success", "is_error": false, "result": "ok", "session_id": "sess-abc"}}])).await;
    api.finish("w1", f1, "succeeded", json!({"result": "ok"})).await;

    // Messages can address any run in the thread and still attach to the root.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{f1}/messages")).json(&json!({"task": "third", "permission_mode": "plan", "effort": ""})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let f2: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let f2run = api.get_run(f2).await;
    assert_eq!(f2run.parent_id, Some(root));
    assert_eq!(f2run.permission_mode.as_deref(), Some("plan"));
    assert_eq!(f2run.effort, None, "empty effort goes back to the agent's default");

    // Thread lists root first; the runs list shows one thread with two follow-ups.
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{f2}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.iter().map(|r| r.id).collect::<Vec<_>>(), vec![root, f1, f2]);
    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    let mine: Vec<&RunSummary> = list.iter().filter(|s| s.run.id == root).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].follow_ups, 2);
    assert_eq!(mine[0].thread_status, RunStatus::Queued);
    assert!(list.iter().all(|s| s.run.parent_id.is_none()), "follow-ups are not listed as threads");

    env.teardown().await;
}

#[tokio::test]
async fn added_repos_round_trip() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let get = || async { api.dev(reqwest::Method::GET, "/v1/repos").send().await.unwrap().json::<Value>().await.unwrap() };
    assert_eq!(get().await, json!({"added": []}));

    let r = api.dev(reqwest::Method::PUT, "/v1/repos").json(&json!({"added": ["b", " a ", "b", ""]})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(get().await, json!({"added": ["a", "b"]}));

    // Replacing drops what is no longer listed.
    api.dev(reqwest::Method::PUT, "/v1/repos").json(&json!({"added": ["c", "a"]})).send().await.unwrap();
    assert_eq!(get().await, json!({"added": ["a", "c"]}));

    let r = Client::new().get(format!("{}/v1/repos", env.base_url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    env.teardown().await;
}


#[tokio::test]
async fn runs_lost_by_a_worker_restart_are_finished_and_stops_on_offline_workers_apply_at_once() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;

    // Worker claims a run, then "restarts": it registers again with no active runs.
    let (_, body) = api.create_run("lost", "r").await;
    let lost: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    let mut sse = Sse::open(&api, lost, None).await;
    sse.next_event(Duration::from_secs(1)).await.unwrap(); // queued
    sse.next_event(Duration::from_secs(1)).await.unwrap(); // running
    api.register("w", &["r"]).await;
    let run = api.get_run(lost).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.result.unwrap()["error"].as_str().unwrap().contains("restarted"));
    let ev = sse.next_event(Duration::from_secs(1)).await.unwrap();
    assert_eq!((ev.kind.as_str(), ev.payload["status"].as_str()), ("status", Some("failed")));

    // A heartbeat arriving right after a claim (in flight before the worker received the claim)
    // leaves the freshly claimed run alone; once past the grace window, omitting it finishes it.
    let (_, body) = api.create_run("kept", "r").await;
    let kept: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    let (_, body) = api.create_run("dropped", "r").await;
    let dropped: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.claim("w", &["r"]).await.unwrap();
    // Ask for a stop on the one about to be dropped: it must end as stopped, not failed.
    api.stop(dropped).await;
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/heartbeat")
        .json(&json!({"id": "w", "capabilities": {}, "active_runs": [kept]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(api.get_run(kept).await.status, RunStatus::Running);
    assert_eq!(api.get_run(dropped).await.status, RunStatus::Running, "in-flight heartbeat must not kill a freshly claimed run");

    sqlx::query("UPDATE runs SET started_at = now() - interval '1 minute' WHERE id = $1")
        .bind(dropped)
        .execute(&env.pool)
        .await
        .unwrap();
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/heartbeat")
        .json(&json!({"id": "w", "capabilities": {}, "active_runs": [kept]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(api.get_run(kept).await.status, RunStatus::Running);
    assert_eq!(api.get_run(dropped).await.status, RunStatus::Stopped);

    // Worker goes offline: a stop finishes the run immediately instead of waiting.
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '2 minutes' WHERE id = 'w'")
        .execute(&env.pool)
        .await
        .unwrap();
    let run = api.stop(kept).await;
    assert_eq!(run.status, RunStatus::Stopped);
    assert!(run.finished_at.is_some());

    env.teardown().await;
}


#[tokio::test]
async fn update_can_be_requested_from_the_page_and_is_delivered_on_heartbeat() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;

    let hb = |caps_version: &str| {
        let api = &api;
        let v = caps_version.to_string();
        async move {
            let r = api
                .worker(reqwest::Method::POST, "/v1/worker/heartbeat")
                .json(&json!({"id": "w", "capabilities": {"version": v}, "active_runs": []}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            r.json::<Value>().await.unwrap()
        }
    };
    const SERVER: &str = "0.1.0 (2026-11-25 6c37830ab)";
    const OLD: &str = "0.1.0 (2026-11-11 ebff2862b)";
    let h = hb(OLD).await;
    assert_eq!(h["update_requested"], false);
    assert_eq!(h["server_version"], SERVER);

    // The page sees the build and that it differs from the control plane's.
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws[0]["capabilities"]["version"], OLD);
    assert_eq!(ws[0]["outdated"], true);
    assert_eq!(ws[0]["nothing_newer"], false);
    assert_eq!(ws[0]["update_requested"], false);

    // Request an update: visible on the next heartbeat and in the workers list.
    let r = api.dev(reqwest::Method::POST, "/v1/workers/w/update").send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let r = api.dev(reqwest::Method::POST, "/v1/workers/ghost/update").send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws[0]["update_requested"], true);
    assert_eq!(hb(OLD).await["update_requested"], true);

    // The worker acknowledges before updating; the flag clears. It came back on the same
    // build (it installs releases, and main is ahead): the page stops offering an update.
    let r = api.worker(reqwest::Method::POST, "/v1/worker/update-ack").json(&json!({"id": "w"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    assert_eq!(hb(OLD).await["update_requested"], false);
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws[0]["outdated"], false, "the update found nothing newer");
    assert_eq!(ws[0]["nothing_newer"], true);

    // The same commit built on another day is the same build.
    assert_eq!(hb("0.1.0 (2026-11-26 6c37830ab)").await["update_requested"], false);
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws[0]["outdated"], false, "same commit as the control plane");
    assert_eq!(ws[0]["nothing_newer"], false);

    api.dev(reqwest::Method::POST, "/v1/workers/w/update").send().await.unwrap();
    api.register("w", &["r"]).await;
    assert_eq!(hb(SERVER).await["update_requested"], false);

    // A preview is asked for the same way and the worker's answer ends it; the list stays with the owner's view.
    assert_eq!(hb(SERVER).await["worktree_cleanup"], Value::Null);
    let post = |body: Value| api.dev(reqwest::Method::POST, "/v1/workers/w/clean-worktrees").json(&body).send();
    assert_eq!(post(json!({"mode": "preview"})).await.unwrap().status(), StatusCode::ACCEPTED);
    let r = api.dev(reqwest::Method::POST, "/v1/workers/ghost/clean-worktrees").json(&json!({"mode": "preview"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    assert_eq!(hb(SERVER).await["worktree_cleanup"], json!({"mode": "preview"}));
    let status = || async {
        api.dev(reqwest::Method::GET, "/v1/workers/w/clean-worktrees").send().await.unwrap().json::<Value>().await.unwrap()
    };
    assert_eq!(status().await["pending"], "preview");
    assert_eq!(status().await["preview"], Value::Null);
    let id = "11111111-1111-4111-8111-111111111111";
    let item = json!({"root_id": id, "repo": "r", "branch": "sidefleet/11111111", "state": "merged", "bytes": 2048});
    let done = |result: Value| api.worker(reqwest::Method::POST, "/v1/worker/worktree-cleanup").json(&json!({"id": "w", "result": result})).send();
    assert_eq!(done(json!({"preview": {"items": [item]}})).await.unwrap().status(), StatusCode::NO_CONTENT);
    assert_eq!(hb(SERVER).await["worktree_cleanup"], Value::Null);
    assert_eq!(status().await["preview"]["items"][0]["state"], "merged");

    // Removing names the worktrees; nothing else can be asked until the machine reports back.
    assert_eq!(post(json!({"mode": "remove", "ids": []})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(post(json!({"mode": "remove", "ids": [id]})).await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(hb(SERVER).await["worktree_cleanup"]["ids"], json!([id]));
    assert_eq!(post(json!({"mode": "preview"})).await.unwrap().status(), StatusCode::CONFLICT);
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws[0]["worktree_cleanup_pending"], "remove");
    assert_eq!(ws[0]["worktree_cleanup"], Value::Null);
    let report = json!({"removed": 1, "freed_bytes": 2048, "kept_in_use": 0, "kept_changes": 0, "kept_unmerged": 0, "failed": 0, "items": [item]});
    assert_eq!(done(json!({"removed": report})).await.unwrap().status(), StatusCode::NO_CONTENT);
    assert_eq!(hb(SERVER).await["worktree_cleanup"], Value::Null);
    let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
    assert_eq!(ws[0]["worktree_cleanup_pending"], Value::Null);
    assert_eq!(ws[0]["worktree_cleanup"]["removed"], 1);
    assert!(ws[0]["worktree_cleanup"]["at"].is_string());
    assert!(ws[0]["worktree_cleanup"].get("items").is_none(), "the list isn't in what everyone polls");
    assert_eq!(status().await["cleanup"]["items"][0]["root_id"], id);

    env.teardown().await;
}

#[tokio::test]
async fn a_run_can_be_pinned_to_a_machine() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    api.register("w2", &["r"]).await;

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r", "worker_id": "nope"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "unknown machine rejected");

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "on w2", "model": "claude-haiku-5-5", "repo": "r", "worker_id": "w2"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.get_run(id).await.pinned_worker_id.as_deref(), Some("w2"));

    assert!(api.claim("w1", &["r"]).await.is_none(), "pinned run leaked to another machine");
    assert_eq!(api.claim("w2", &["r"]).await.expect("chosen machine claims it").id, id);
}

#[tokio::test]
async fn runs_carry_an_agent_and_only_machines_with_it_claim_them() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let create = |body: Value| api.dev(reqwest::Method::POST, "/v1/runs").json(&body).send();

    // Validation: known agents only, and a model that suits the agent.
    let r = create(json!({"task": "x", "agent": "gemini", "model": "m", "repo": "r"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    assert!(r.text().await.unwrap().contains("claude, codex, opencode"));
    let r = create(json!({"task": "x", "agent": "claude", "model": "gpt-6-luna", "repo": "r"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "a Claude Code task takes a Claude model");
    let r = create(json!({"task": "x", "agent": "opencode", "model": "--yolo", "repo": "r"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "a model must not look like a flag");

    let id_of = |v: Value| -> Uuid { v["id"].as_str().unwrap().parse().unwrap() };
    let r = create(json!({"task": "kimi", "agent": "opencode", "model": "openrouter/moonshotai/kimi-k2", "repo": "r"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let oc = id_of(r.json().await.unwrap());
    let r = create(json!({"task": "codex default model", "agent": "codex", "repo": "r"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED, "codex may use the machine's default model");
    let cx = id_of(r.json().await.unwrap());
    let (_, body) = api.create_run("no agent given", "r").await;
    let cl = id_of(body);

    let run = api.get_run(oc).await;
    assert_eq!(run.agent, sidefleet_core::Agent::Opencode);
    assert_eq!(run.model, "openrouter/moonshotai/kimi-k2");
    assert_eq!(api.get_run(cx).await.model, "");
    assert_eq!(api.get_run(cl).await.agent, sidefleet_core::Agent::Claude, "claude is the default");

    let claim = |agents: Value| {
        api.worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": "w", "repos": ["r"], "busy_repos": [], "agents": agents}))
            .send()
    };
    // A worker from before agents existed sends none and only gets Claude Code tasks.
    assert_eq!(api.claim("w", &["r"]).await.expect("old worker claims").id, cl);
    let r = claim(json!(["claude"])).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT, "no claude tasks left");
    let r = claim(json!(["codex", "opencode"])).await.unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().id, oc, "oldest first among the agents it has");
    let r = claim(json!(["codex"])).await.unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().id, cx);

    // A follow-up keeps the thread's agent; its model is checked against that agent.
    api.post_events("w", oc, json!([{"kind": "agent_init", "payload": {"session_id": "ses_1"}}])).await;
    api.finish("w", oc, "succeeded", json!({})).await;
    let reply = |body: Value| api.dev(reqwest::Method::POST, &format!("/v1/runs/{oc}/messages")).json(&body).send();
    let r = reply(json!({"task": "more", "model": "claude-opus-5-5"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED, "any valid id is a valid opencode model");
    let f = id_of(r.json().await.unwrap());
    let run = api.get_run(f).await;
    assert_eq!(run.agent, sidefleet_core::Agent::Opencode);
    assert_eq!(run.resume_session_id.as_deref(), Some("ses_1"));
    env.teardown().await;
}

/// Claim with what a current worker sends: its agents and its task slots.
async fn claim_with(api: &Api, worker: &str, agents: &[&str], parallel: usize, active: usize) -> Option<Run> {
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": worker, "repos": ["r"], "busy_repos": [], "agents": agents,
                      "slots": {"parallel": parallel, "active": active}}))
        .send()
        .await
        .unwrap();
    match r.status() {
        StatusCode::NO_CONTENT => None,
        StatusCode::OK => Some(r.json().await.unwrap()),
        s => panic!("unexpected claim status {s}: {}", r.text().await.unwrap()),
    }
}

async fn create_id(api: &Api, body: Value) -> Uuid {
    let r = api.dev(reqwest::Method::POST, "/v1/runs").json(&body).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn unpinned_runs_go_to_the_least_busy_machine_first() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("busy", &["r"]).await;
    api.register("idle", &["r"]).await;
    let task = json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r"});

    // `idle` reports 4 free slots (nothing queued yet); `busy` has 1 of 2 free.
    assert!(claim_with(&api, "idle", &["claude"], 4, 0).await.is_none());
    let id = create_id(&api, task.clone()).await;
    assert!(claim_with(&api, "busy", &["claude"], 2, 1).await.is_none(), "left for the machine with more free slots");
    assert_eq!(claim_with(&api, "idle", &["claude"], 4, 0).await.expect("least busy claims").id, id);

    // The claim counted: `idle` now has 3 free, still more than `busy`.
    let id = create_id(&api, task.clone()).await;
    assert!(claim_with(&api, "busy", &["claude"], 2, 1).await.is_none());
    // A tie goes to whoever asks first.
    assert_eq!(claim_with(&api, "busy", &["claude"], 4, 1).await.expect("equal free slots").id, id);

    // The better machine does not stall a run: after the grace period anyone may take it.
    let id = create_id(&api, task.clone()).await;
    assert!(claim_with(&api, "busy", &["claude"], 2, 1).await.is_none());
    sqlx::query("UPDATE runs SET created_at = now() - interval '11 seconds' WHERE id = $1").bind(id).execute(&env.pool).await.unwrap();
    assert_eq!(claim_with(&api, "busy", &["claude"], 2, 1).await.expect("after the grace period").id, id);

    // Pinned runs and workers that report no slots are not balanced.
    let id = create_id(&api, json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r", "worker_id": "busy"})).await;
    assert_eq!(claim_with(&api, "busy", &["claude"], 2, 1).await.expect("pinned here").id, id);
    let id = create_id(&api, task.clone()).await;
    assert_eq!(api.claim("busy", &["r"]).await.expect("an older worker claims as before").id, id);

    // Only machines that could take the run count: online, with the repo and the agent.
    let id = create_id(&api, json!({"task": "x", "agent": "codex", "repo": "r"})).await;
    assert_eq!(claim_with(&api, "busy", &["claude", "codex"], 2, 1).await.expect("idle has no codex").id, id);
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '1 minute' WHERE id = 'idle'").execute(&env.pool).await.unwrap();
    let id = create_id(&api, task.clone()).await;
    assert_eq!(claim_with(&api, "busy", &["claude"], 2, 1).await.expect("idle is offline").id, id);

    env.teardown().await;
}

#[tokio::test]
async fn a_usage_limit_moves_the_run_to_another_machine_once() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    api.register("w2", &["r"]).await;
    let task = json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r"});
    let limits = || async {
        let ws: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json().await.unwrap();
        ws.into_iter().map(|w| (w["id"].as_str().unwrap().to_string(), w["limited_until"].clone())).collect::<std::collections::HashMap<_, _>>()
    };
    let finish = |worker: &'static str, id: Uuid, result: Value, limit: Value| {
        api.worker(reqwest::Method::POST, &format!("/v1/worker/runs/{id}/finish?worker_id={worker}"))
            .json(&json!({"status": "failed", "result": result, "usage_limit": limit}))
            .send()
    };

    // w1 runs the task and Claude Code reports the account's usage limit (captured output).
    let id = create_id(&api, task.clone()).await;
    assert_eq!(claim_with(&api, "w1", &["claude"], 2, 0).await.unwrap().id, id);
    let mut stream = sidefleet_core::AgentStream::new(sidefleet_core::Agent::Claude, "claude-haiku-5-5", "/tmp/r");
    let mut events = Vec::new();
    for line in include_str!("../../core/tests/fixtures/claude_usage_limit.jsonl").lines() {
        if let sidefleet_core::MappedLine::Events(evs) = stream.map_line(line) {
            events.extend(evs);
        }
    }
    let result = events.iter().rev().find(|e| e.kind == "result").unwrap().payload.clone();
    let limit = sidefleet_core::result_usage_limit(&result).expect("fixture is a usage limit");
    api.post_events("w1", id, serde_json::to_value(&events).unwrap()).await;
    let r = finish("w1", id, json!({"error": "agent reported an error", "result": result}), json!(limit)).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let run: Run = r.json().await.unwrap();
    assert_eq!(run.status, RunStatus::Queued, "re-queued for another machine");
    assert_eq!(run.worker_id, None);
    assert_eq!(run.session_id, None, "w1's session does not follow the run");

    // w1 is left alone for Claude Code until the limit resets (the fixture's reset has passed: an hour).
    let until: chrono::DateTime<chrono::Utc> = serde_json::from_value(limits().await["w1"]["claude"].clone()).expect("w1 limited");
    let left = until - chrono::Utc::now();
    assert!(left > chrono::Duration::minutes(55) && left <= chrono::Duration::minutes(60), "{left}");
    assert_eq!(limits().await["w2"], json!({}));
    assert!(claim_with(&api, "w1", &["claude"], 2, 0).await.is_none(), "limited machine skipped");
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM run_events WHERE run_id = $1 ORDER BY seq").bind(id).fetch_all(&env.pool).await.unwrap();
    assert!(kinds.contains(&"usage_limit".to_string()), "{kinds:?}");
    assert_eq!(kinds.last().unwrap(), "status");

    // w2 takes it. If w2 is limited too the run fails: it is re-queued only once.
    assert_eq!(claim_with(&api, "w2", &["claude"], 2, 0).await.expect("other machine claims").id, id);
    let resets = chrono::Utc::now() + chrono::Duration::hours(3);
    let r = finish("w2", id, json!({"error": "limit"}), json!({"resets_at": resets})).await.unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().status, RunStatus::Failed);
    let until: chrono::DateTime<chrono::Utc> = serde_json::from_value(limits().await["w2"]["claude"].clone()).unwrap();
    assert!((until - resets).num_seconds().abs() <= 1, "the reported reset time is used");

    // Limits are per agent: w1 still takes Codex tasks.
    let claude = create_id(&api, task.clone()).await;
    let codex = create_id(&api, json!({"task": "x", "agent": "codex", "repo": "r"})).await;
    assert_eq!(claim_with(&api, "w1", &["claude", "codex"], 2, 0).await.unwrap().id, codex);
    assert!(claim_with(&api, "w2", &["claude"], 2, 0).await.is_none());

    // Once the limit resets the machine takes Claude Code tasks again.
    sqlx::query("UPDATE worker_limits SET until = now() - interval '1 second'").execute(&env.pool).await.unwrap();
    assert_eq!(limits().await["w1"], json!({}));
    assert_eq!(claim_with(&api, "w2", &["claude"], 2, 0).await.unwrap().id, claude);

    // A pinned run is never moved; nor is a run no other machine can take.
    let pinned = create_id(&api, json!({"task": "x", "model": "claude-haiku-5-5", "repo": "r", "worker_id": "w1"})).await;
    assert_eq!(claim_with(&api, "w1", &["claude"], 2, 0).await.unwrap().id, pinned);
    let r = finish("w1", pinned, json!({}), json!({})).await.unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().status, RunStatus::Failed);
    let lone = create_id(&api, task.clone()).await;
    sqlx::query("UPDATE worker_limits SET until = now() - interval '1 second'").execute(&env.pool).await.unwrap();
    assert_eq!(claim_with(&api, "w1", &["claude"], 2, 0).await.unwrap().id, lone);
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '1 minute' WHERE id = 'w2'").execute(&env.pool).await.unwrap();
    let r = finish("w1", lone, json!({}), json!({})).await.unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().status, RunStatus::Failed, "w2 is offline");

    env.teardown().await;
}

#[tokio::test]
async fn a_failover_run_whose_machine_drops_moves_to_another_machine() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("laptop", &["r"]).await;
    api.register("desktop", &["r"]).await;

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "fix the flaky test", "model": "claude-sonnet-5-5", "repo": "r", "failover": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let lost: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert!(api.get_run(lost).await.failover);
    let claimed = api.claim("laptop", &["r"]).await.unwrap();
    assert_eq!(claimed.id, lost);
    let (s, _) = api
        .post_events(
            "laptop",
            lost,
            json!([
                {"kind": "assistant_text", "payload": {"text": "The test races on the clock."}},
                {"kind": "tool_use", "payload": {"id": "t1", "name": "Edit", "summary": "src/clock.rs"}},
                {"kind": "tool_result", "payload": {"tool_use_id": "t1", "content": "ok"}},
                {"kind": "checkpoint", "payload": {"branch": "sidefleet/abcd1234", "sha": "0123456789abcdef"}}
            ]),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    // A run without failover on the same machine is only failed.
    let (_, body) = api.create_run("plain", "r").await;
    let plain: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.claim("laptop", &["r"]).await.unwrap().id, plain);

    // The laptop sleeps: no heartbeats for two minutes, then the reaper runs.
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '2 minutes' WHERE id = 'laptop'")
        .execute(&env.pool)
        .await
        .unwrap();
    sidefleet_server::db::reap_orphaned_runs(&env.pool, 90).await.unwrap();

    let run = api.get_run(lost).await;
    assert_eq!(run.status, RunStatus::Failed);
    let p = api.get_run(plain).await;
    assert_eq!(p.status, RunStatus::Failed);

    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{lost}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 2);
    let moved = &thread[1];
    assert_eq!(moved.status, RunStatus::Queued);
    assert_eq!(moved.parent_id, Some(lost));
    assert_eq!(moved.moved_from, Some(lost));
    assert_eq!(moved.pinned_worker_id, None);
    assert_eq!(moved.resume_session_id, None);
    assert_eq!(moved.resume_from_branch.as_deref(), Some("sidefleet/abcd1234"));
    assert_eq!((moved.agent, moved.model.as_str(), moved.repo.as_str()), (run.agent, "claude-sonnet-5-5", "r"));
    assert!(moved.task.starts_with("fix the flaky test"));
    assert!(moved.task.contains("The test races on the clock."));
    assert!(moved.task.contains("- Edit src/clock.rs"));
    assert!(moved.task.contains("Continue from branch sidefleet/abcd1234 at 0123456789abcdef"));
    assert_eq!(run.result.unwrap()["moved_to"].as_str(), Some(moved.id.to_string().as_str()));

    // The page learns of the move from the lost run's stream.
    let mut sse = Sse::open(&api, lost, None).await;
    let mut saw_move = false;
    while let Some(ev) = sse.next_event(Duration::from_secs(1)).await {
        if ev.kind == "status" && ev.payload["status"] == "failed" {
            assert_eq!(ev.payload["reason"], "worker lost, moved");
            assert_eq!(ev.payload["moved_to"].as_str(), Some(moved.id.to_string().as_str()));
            saw_move = true;
            break;
        }
    }
    assert!(saw_move);

    // The laptop wakes up and cannot take it back; the desktop can.
    api.register("laptop", &["r"]).await;
    assert!(api.claim("laptop", &["r"]).await.is_none());
    let taken = api.claim("desktop", &["r"]).await.unwrap();
    assert_eq!(taken.id, moved.id);
    assert_eq!(taken.resume_from_branch.as_deref(), Some("sidefleet/abcd1234"));

    // A moved run does not move again: losing the desktop too just fails it.
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '2 minutes' WHERE id = 'desktop'")
        .execute(&env.pool)
        .await
        .unwrap();
    sidefleet_server::db::reap_orphaned_runs(&env.pool, 90).await.unwrap();
    assert_eq!(api.get_run(moved.id).await.status, RunStatus::Failed);
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{lost}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 2);

    env.teardown().await;
}

#[tokio::test]
async fn a_failover_run_lost_to_a_worker_restart_moves_unless_a_stop_was_pending() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let create = |task: &'static str| {
        api.dev(reqwest::Method::POST, "/v1/runs")
            .json(&json!({"task": task, "model": "claude-sonnet-5-5", "repo": "r", "failover": true}))
            .send()
    };
    let moving: Uuid = create("keep going").await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let stopping: Uuid = create("stop me").await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.stop(stopping).await;
    api.register("w", &["r"]).await; // restarted with nothing running

    assert_eq!(api.get_run(stopping).await.status, RunStatus::Stopped);
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{stopping}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 1);

    assert_eq!(api.get_run(moving).await.status, RunStatus::Failed);
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{moving}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 2);
    assert_eq!(thread[1].moved_from, Some(moving));
    // Nothing was pushed: the replacement starts from the repository, not a branch.
    assert_eq!(thread[1].resume_from_branch, None);
    assert!(thread[1].task.contains("No work was pushed"));
    assert!(api.claim("w", &["r"]).await.is_none());
    // After the grace period the machine that lost it may continue it after all.
    sqlx::query("UPDATE runs SET created_at = now() - interval '11 minutes' WHERE id = $1")
        .bind(thread[1].id)
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(api.claim("w", &["r"]).await.unwrap().id, thread[1].id);

    env.teardown().await;
}


async fn send_message(api: &Api, run: Uuid, task: &str) -> Uuid {
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{run}/messages")).json(&json!({"task": task})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED, "{}", r.text().await.unwrap());
    r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn messages_queue_behind_a_running_one_and_resume_its_session() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    api.register("w2", &["r"]).await;

    let (_, v) = api.create_run("first", "r").await;
    let root: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    // Queued while the root has not even started: no session or machine yet.
    let m1 = send_message(&api, root, "second").await;
    let m1run = api.get_run(m1).await;
    assert_eq!(m1run.status, RunStatus::Queued);
    assert_eq!(m1run.resume_session_id, None);
    assert_eq!(m1run.pinned_worker_id, None);

    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, root);
    assert!(api.claim("w1", &["r"]).await.is_none(), "a message must wait for the one before it");
    api.post_events("w1", root, json!([{"kind": "agent_init", "payload": {"session_id": "s1"}}])).await;
    let m2 = send_message(&api, root, "third").await;

    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(list.iter().find(|s| s.run.id == root).unwrap().thread_status, RunStatus::Running, "the running message wins over queued ones");

    // Send now: stop the running message; the next one continues its session on the same machine.
    api.stop(root).await;
    api.finish("w1", root, "stopped", json!({})).await;
    assert!(api.claim("w2", &["r"]).await.is_none(), "the queued message must stay on the machine with the session");
    let c = api.claim("w1", &["r"]).await.expect("next message claimable once the previous finished");
    assert_eq!(c.id, m1);
    assert_eq!(c.resume_session_id.as_deref(), Some("s1"));
    assert_eq!(api.get_run(m1).await.pinned_worker_id.as_deref(), Some("w1"));
    assert!(api.claim("w1", &["r"]).await.is_none());
    api.post_events("w1", m1, json!([{"kind": "result", "payload": {"session_id": "s2", "result": "ok"}}])).await;
    api.finish("w1", m1, "succeeded", json!({})).await;
    let c = api.claim("w1", &["r"]).await.unwrap();
    assert_eq!(c.id, m2);
    assert_eq!(c.resume_session_id.as_deref(), Some("s2"), "resumes the latest session, settled at claim time");
    api.finish("w1", m2, "succeeded", json!({})).await;

    // A queued message behind a run that never started a session (its machine restarted, say)
    // starts a new session on the same machine, with the conversation so far.
    let (_, v) = api.create_run("other", "r").await;
    let root2: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    let n1 = send_message(&api, root2, "follow").await;
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, root2);
    api.finish("w1", root2, "failed", json!({"error": "boom"})).await;
    assert!(claim_with_transcripts(&api, "w2").await.is_none(), "it stays on the machine with the files");
    let c = claim_with_transcripts(&api, "w1").await.expect("claimed, not failed");
    assert_eq!((c.id, c.resume_session_id), (n1, None));
    let ctx = c.context.expect("a transcript to start from");
    assert!(ctx.contains("other") && ctx.contains("failed before finishing"), "{ctx}");
    api.post_events("w1", n1, json!([{"kind": "agent_init", "payload": {"session_id": "t1"}}])).await;
    api.finish("w1", n1, "succeeded", json!({})).await;
    // The message after that resumes the new session.
    let n2 = send_message(&api, root2, "more").await;
    let c = claim_with_transcripts(&api, "w1").await.unwrap();
    assert_eq!((c.id, c.resume_session_id.as_deref()), (n2, Some("t1")));
    api.finish("w1", n2, "succeeded", json!({})).await;

    // A finished thread without any session takes a reply too, on the same machine.
    let (_, v) = api.create_run("third thread", "r").await;
    let root3: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, root3);
    api.finish("w1", root3, "failed", json!({"error": "boom"})).await;
    let p1 = send_message(&api, root3, "try again").await;
    assert_eq!(api.get_run(p1).await.pinned_worker_id.as_deref(), Some("w1"));
    // A machine too old to hand its agent a transcript fails it, saying why.
    assert!(api.claim("w1", &["r"]).await.is_none());
    let p1run = api.get_run(p1).await;
    assert_eq!(p1run.status, RunStatus::Failed);
    assert!(p1run.result.unwrap()["error"].as_str().unwrap().contains("too old"));

    env.teardown().await;
}

/// A claim from a machine that can hand its agent a transcript (every one since forks).
async fn claim_with_transcripts(api: &Api, worker: &str) -> Option<Run> {
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": worker, "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": ["agent", "fork"]}))
        .send()
        .await
        .unwrap();
    if r.status() == StatusCode::NO_CONTENT { None } else { Some(r.json().await.unwrap()) }
}

/// An expired sign-in puts the task back in the queue and forgets the session it reported.
/// Stopping it there must not lock the thread: messages after it start a new session.
#[tokio::test]
async fn a_task_stopped_after_its_agent_was_signed_out_still_takes_messages() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;

    let (_, v) = api.create_run("look into payments", "r").await;
    let root: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, root);
    // Claude Code reports a session even when all it does is fail to sign in.
    api.post_events("w1", root, json!([{"kind": "agent_init", "payload": {"session_id": "dead"}}])).await;
    let waiting = send_message(&api, root, "are you there?").await;
    let r = api
        .worker(reqwest::Method::POST, &format!("/v1/worker/runs/{root}/finish?worker_id=w1"))
        .json(&json!({"status": "failed", "signed_out": "Failed to authenticate: OAuth session expired and could not be refreshed"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let run = api.get_run(root).await;
    assert_eq!((run.status, run.session_id), (RunStatus::Queued, None));
    api.stop(root).await;
    assert_eq!(api.get_run(root).await.status, RunStatus::Stopped);

    // Signed in again, the machine takes the message that was waiting.
    api.register("w1", &["r"]).await;
    let c = claim_with_transcripts(&api, "w1").await.expect("claimed, not failed");
    assert_eq!((c.id, c.resume_session_id), (waiting, None));
    assert!(c.context.unwrap().contains("look into payments"));
    api.finish("w1", waiting, "failed", json!({"error": "boom"})).await;

    // And one sent once everything has ended.
    let again = send_message(&api, root, "try again").await;
    let c = claim_with_transcripts(&api, "w1").await.unwrap();
    assert_eq!((c.id, c.resume_session_id), (again, None));
    let ctx = c.context.unwrap();
    assert!(ctx.contains("look into payments") && ctx.contains("are you there?"), "{ctx}");

    env.teardown().await;
}

#[tokio::test]
async fn tool_result_images_are_stored_apart_and_served_to_the_page() {
    use base64::Engine;
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let (_, v) = api.create_run("screenshot please", "r").await;
    let id: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    api.claim("w1", &["r"]).await.unwrap();

    // 3 MB: past axum's default body limit, which the events route raises.
    let png: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let (status, _) = api.post_events("w1", id, json!([
        {"kind": "tool_use", "payload": {"id": "t1", "name": "Read", "summary": "shot.png"}},
        {"kind": "tool_result", "payload": {"tool_use_id": "t1", "content": "[image]", "images": [
            {"media_type": "image/png", "data": b64},
            {"media_type": "image/svg+xml", "data": "PHN2Zz4="},
        ]}},
    ])).await;
    assert_eq!(status, StatusCode::OK);
    api.finish("w1", id, "succeeded", json!({})).await;

    let mut sse = Sse::open(&api, id, None).await;
    let mut refs = Vec::new();
    while let Some(ev) = sse.next_event(Duration::from_secs(5)).await {
        if ev.kind == "tool_result" {
            refs = ev.payload["images"].as_array().cloned().unwrap_or_default();
        }
    }
    assert_eq!(refs.len(), 1, "the SVG is dropped: {refs:?}");
    assert!(refs[0].get("data").is_none(), "image data must not be stored in the event");
    assert_eq!(refs[0]["media_type"], "image/png");
    assert_eq!(refs[0]["bytes"], 3_000_000);

    let img = refs[0]["id"].as_str().unwrap();
    let r = api.dev(reqwest::Method::GET, &format!("/v1/images/{img}")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.bytes().await.unwrap().as_ref(), png.as_slice());
    let r = Client::new().get(format!("{}/v1/images/{img}", env.base_url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let r = api.dev(reqwest::Method::GET, &format!("/v1/images/{}", Uuid::new_v4())).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    env.teardown().await;
}

#[tokio::test]
async fn shown_pages_are_stored_apart_and_served_as_text() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let (_, v) = api.create_run("mock it up", "r").await;
    let id: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    api.claim("w1", &["r"]).await.unwrap();

    let html = "<!doctype html><h1>Night shift</h1><script>const k = 'ghp_abcdefghijklmnopqrstuvwxyz0123';</script>";
    let (status, _) = api.post_events("w1", id, json!([
        {"kind": "tool_use", "payload": {"id": "t1", "name": "mcp__sidefleet__show_html", "summary": "docs/night.html"}},
        {"kind": "tool_result", "payload": {"tool_use_id": "t1", "content": "Shown", "page": {"title": "Night shift", "html": html}}},
        {"kind": "tool_use", "payload": {"id": "t2", "name": "mcp__sidefleet__show_html", "summary": "big.html"}},
        {"kind": "tool_result", "payload": {"tool_use_id": "t2", "content": "Shown", "page": {"title": "Big", "html": "x".repeat(sidefleet_core::MAX_PAGE_BYTES + 1)}}},
    ])).await;
    assert_eq!(status, StatusCode::OK);
    api.finish("w1", id, "succeeded", json!({})).await;

    let mut sse = Sse::open(&api, id, None).await;
    let mut results = Vec::new();
    while let Some(ev) = sse.next_event(Duration::from_secs(5)).await {
        if ev.kind == "tool_result" {
            results.push(ev.payload);
        }
    }
    assert_eq!(results.len(), 2);
    assert!(results[1].get("page").is_none(), "a page past the limit is dropped: {}", results[1]);
    let page = &results[0]["page"];
    assert!(page.get("html").is_none(), "the HTML must not be stored in the event");
    assert_eq!(page["title"], "Night shift");

    let pid = page["id"].as_str().unwrap();
    let r = api.dev(reqwest::Method::GET, &format!("/v1/pages/{pid}")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["content-type"], "text/plain; charset=utf-8", "never served as HTML from this origin");
    assert_eq!(r.headers()["content-security-policy"], "default-src 'none'; sandbox");
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    let text = r.text().await.unwrap();
    assert!(text.starts_with("<!doctype html><h1>Night shift</h1>"), "{text}");
    assert!(!text.contains("ghp_abc"), "secrets are redacted: {text}");
    assert_eq!(page["bytes"], text.len());
    let r = Client::new().get(format!("{}/v1/pages/{pid}", env.base_url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let r = api.dev(reqwest::Method::GET, &format!("/v1/pages/{}", Uuid::new_v4())).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    env.teardown().await;
}

#[tokio::test]
async fn images_attached_to_tasks_and_replies_reach_the_worker() {
    use base64::Engine;
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let png = vec![137u8, 80, 78, 71, 1, 2, 3];
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let body = |images: Value| json!({"task": "look", "model": "claude-sonnet-5-5", "repo": "r", "images": images});

    for (images, why) in [
        (json!([{"media_type": "image/svg+xml", "data": "PHN2Zz4="}]), "not a raster image"),
        (json!([{"media_type": "image/png", "data": "not base64!"}]), "not base64"),
        (json!(vec![json!({"media_type": "image/png", "data": b64}); 9]), "too many"),
    ] {
        let r = api.dev(reqwest::Method::POST, "/v1/runs").json(&body(images)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{why}");
    }

    let id = create_id(&api, body(json!([{"media_type": "image/png", "data": b64}]))).await;
    let run = api.claim("w1", &["r"]).await.unwrap();
    assert_eq!(run.id, id);
    assert_eq!(run.images.len(), 1);
    assert_eq!(run.images[0].media_type, "image/png");
    assert_eq!(api.get_run(id).await.images, run.images, "the page sees them too");
    let r = api.worker(reqwest::Method::GET, &format!("/v1/worker/images/{}", run.images[0].id)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.bytes().await.unwrap().as_ref(), png.as_slice());

    // A reply carries its own images.
    api.post_events("w1", id, json!([{"kind": "agent_init", "payload": {"model": "claude-sonnet-5-5", "session_id": "s1"}}])).await;
    api.finish("w1", id, "succeeded", json!({"session_id": "s1"})).await;
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/messages"))
        .json(&json!({"task": "and this one?", "images": [{"media_type": "image/png", "data": b64}, {"media_type": "image/png", "data": b64}]}))
        .send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let next = api.claim("w1", &["r"]).await.unwrap();
    assert_eq!(next.images.len(), 2);
    assert_ne!(next.images[0].id, run.images[0].id);

    env.teardown().await;
}

#[tokio::test]
async fn files_attached_to_tasks_and_replies_reach_the_worker_as_downloads() {
    use base64::Engine;
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let md = b"# Plan\n\n- do the thing\n".to_vec();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&md);
    let body = |files: Value| json!({"task": "follow the plan", "model": "claude-sonnet-5-5", "repo": "r", "files": files});

    for (files, why) in [
        (json!([{"name": "a.md", "data": "not base64!"}]), "not base64"),
        (json!(vec![json!({"name": "a.md", "data": b64}); 9]), "too many"),
    ] {
        let r = api.dev(reqwest::Method::POST, "/v1/runs").json(&body(files)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{why}");
    }

    // Any type, and the name loses its folders.
    let id = create_id(&api, body(json!([{"name": "../../docs/plan.md", "media_type": "text/markdown", "data": b64}]))).await;
    let run = api.claim("w1", &["r"]).await.unwrap();
    assert_eq!(run.id, id);
    assert_eq!(run.files.len(), 1);
    assert_eq!(run.files[0].name, "plan.md");
    assert_eq!(run.files[0].media_type, "text/markdown");
    assert_eq!(run.files[0].bytes, md.len());
    assert_eq!(api.get_run(id).await.files, run.files, "the page sees them too");
    let r = api.worker(reqwest::Method::GET, &format!("/v1/worker/files/{}", run.files[0].id)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.bytes().await.unwrap().as_ref(), md.as_slice());

    // The page only ever gets it as a download, whatever its type.
    let r = api.dev(reqwest::Method::GET, &format!("/v1/files/{}", run.files[0].id)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["content-type"], "application/octet-stream");
    assert!(r.headers()["content-disposition"].to_str().unwrap().starts_with("attachment; filename=\"plan.md\""));
    let r = Client::new().get(format!("{}/v1/files/{}", env.base_url, run.files[0].id)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "needs the key");

    // A reply carries its own files.
    api.post_events("w1", id, json!([{"kind": "agent_init", "payload": {"model": "claude-sonnet-5-5", "session_id": "s1"}}])).await;
    api.finish("w1", id, "succeeded", json!({"session_id": "s1"})).await;
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/messages"))
        .json(&json!({"task": "and these", "files": [{"name": "a.txt", "data": b64}, {"name": "b.csv", "data": b64}]}))
        .send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let next = api.claim("w1", &["r"]).await.unwrap();
    assert_eq!(next.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a.txt", "b.csv"]);
    assert_eq!(next.files[0].media_type, "application/octet-stream", "no type given");

    env.teardown().await;
}

#[tokio::test]
async fn a_queued_message_follows_a_failover_run_to_its_new_machine() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("laptop", &["r"]).await;
    api.register("desktop", &["r"]).await;
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "fix it", "model": "claude-sonnet-5-5", "repo": "r", "failover": true}))
        .send()
        .await
        .unwrap();
    let root: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.claim("laptop", &["r"]).await.unwrap().id, root);
    api.post_events("laptop", root, json!([{"kind": "agent_init", "payload": {"session_id": "on-laptop"}}])).await;
    let queued = send_message(&api, root, "and add a test").await;

    // The laptop drops; the run moves. The queued message waits for the moved run, not the dead machine.
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '2 minutes' WHERE id = 'laptop'").execute(&env.pool).await.unwrap();
    sidefleet_server::db::reap_orphaned_runs(&env.pool, 90).await.unwrap();
    let moved = api.claim("desktop", &["r"]).await.expect("desktop takes the moved run");
    assert_ne!(moved.id, queued);
    assert!(moved.moved_from.is_some());
    assert!(api.claim("desktop", &["r"]).await.is_none(), "the message waits for the moved run");
    api.post_events("desktop", moved.id, json!([{"kind": "agent_init", "payload": {"session_id": "on-desktop"}}])).await;
    api.finish("desktop", moved.id, "succeeded", json!({})).await;

    let c = api.claim("desktop", &["r"]).await.expect("then the message runs where the thread now lives");
    assert_eq!(c.id, queued);
    assert_eq!(c.resume_session_id.as_deref(), Some("on-desktop"));
    env.teardown().await;
}

#[tokio::test]
async fn restores_go_only_to_workers_that_can_run_them_and_need_a_snapshot() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let restore = |id: Uuid| api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/restore")).send();
    let before = "0123456789abcdef0123456789abcdef01234567";

    let (_, body) = api.create_run("task", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(restore(id).await.unwrap().status(), StatusCode::CONFLICT, "busy while queued");
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", id, json!([{"kind": "agent_init", "payload": {"session_id": "s1"}}])).await;
    api.finish("w", id, "succeeded", json!({})).await;
    let r = restore(id).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("no snapshot"));

    // With a snapshot: a restore run is queued, pinned to the machine, carrying the session.
    let (_, body) = api.create_run("task 2", "r").await;
    let id2: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", id2, json!([
        {"kind": "agent_init", "payload": {"session_id": "s2"}},
        {"kind": "snapshot", "payload": {"before": before, "after": before, "files": []}},
    ])).await;
    api.finish("w", id2, "succeeded", json!({})).await;
    let r = restore(id2).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let rid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let run = api.get_run(rid).await;
    assert_eq!(run.kind, "restore");
    assert_eq!(run.restore_to.as_deref(), Some(before));
    assert_eq!(run.parent_id, Some(id2));
    assert_eq!(run.pinned_worker_id.as_deref(), Some("w"));
    assert_eq!(run.session_id.as_deref(), Some("s2"));

    // A worker that doesn't say it can restore never gets it; one that does, does.
    assert!(api.claim("w", &["r"]).await.is_none(), "older worker must not run a restore as a task");
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": "w", "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": ["agent", "restore"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().id, rid);
    api.finish("w", rid, "succeeded", json!({})).await;

    // A follow-up after the restore resumes the same session.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id2}/messages")).json(&json!({"task": "next"})).send().await.unwrap();
    let f: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.get_run(f).await.resume_session_id.as_deref(), Some("s2"));

    // In-place tasks can't be restored.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "inplace", "model": "claude-haiku-5-5", "repo": "r", "isolation": "checkout"}))
        .send()
        .await
        .unwrap();
    let ip: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let claimed = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": "w", "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": ["agent", "restore"]}))
        .send()
        .await
        .unwrap()
        .json::<Run>()
        .await
        .unwrap();
    // The queued follow-up is older; finish it first, then the in-place task.
    assert_eq!(claimed.id, f);
    api.finish("w", f, "succeeded", json!({})).await;
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", ip, json!([{"kind": "snapshot", "payload": {"before": before}}])).await;
    api.finish("w", ip, "succeeded", json!({})).await;
    let r = restore(ip).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("in the checkout"));

    // A message whose agent never started a session can still be restored: a restore starts no agent.
    let (_, body) = api.create_run("task 3", "r").await;
    let id3: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", id3, json!([{"kind": "snapshot", "payload": {"before": before, "after": before}}])).await;
    api.finish("w", id3, "failed", json!({"error": "agent crashed"})).await;
    let r = restore(id3).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let rid3: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": "w", "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": ["agent", "restore"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().id, rid3, "not failed for having no session to continue");
    env.teardown().await;
}

#[tokio::test]
async fn forks_start_a_thread_with_any_agent_where_the_files_are() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    // `w` has only Claude Code; `w2` has Codex too.
    for (id, agents) in [("w", json!({"claude": {"version": "1", "signed_in": true}})), ("w2", json!({"claude": {"version": "1", "signed_in": true}, "codex": {"version": "1"}}))] {
        let r = api
            .worker(reqwest::Method::POST, "/v1/worker/register")
            .json(&json!({"id": id, "display_name": id, "capabilities": {"repos": [{"name": "r", "path": "/tmp/r"}], "agents": agents}, "active_runs": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    let fork = |id: Uuid, body: Value| api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/fork")).json(&body).send();
    let claim = |worker: &'static str, kinds: Value| {
        api.worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": worker, "repos": ["r"], "busy_repos": [], "agents": ["claude", "codex"], "kinds": kinds}))
            .send()
    };
    let after = "89abcdef0123456789abcdef0123456789abcdef";

    let (_, body) = api.create_run("build the parser", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    let r = fork(id, json!({"task": "x", "agent": "codex"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT, "not while it is queued");
    assert_eq!(claim("w", json!(["agent"])).await.unwrap().json::<Run>().await.unwrap().id, id);
    api.post_events("w", id, json!([
        {"kind": "assistant_text", "payload": {"text": "Parser done."}},
        {"kind": "snapshot", "payload": {"before": after, "after": after, "files": []}},
    ])).await;
    api.finish("w", id, "succeeded", json!({})).await;

    // Validation: agent, model, empty message.
    assert_eq!(fork(id, json!({"task": "x", "agent": "gemini"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(fork(id, json!({"task": "x", "agent": "claude", "model": "gpt-fake"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(fork(id, json!({"task": " ", "agent": "codex"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    // The files are on `w`, which has no Codex.
    let r = fork(id, json!({"task": "review it", "agent": "codex", "model": "gpt-fake"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    assert!(r.text().await.unwrap().contains("w doesn't have codex"));

    // Or on another machine, chosen: there it starts from that machine's HEAD, without the files.
    let r = fork(id, json!({"task": "review it", "agent": "codex", "worker_id": "w2"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let elsewhere = api.get_run(r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()).await;
    assert_eq!((elsewhere.pinned_worker_id.as_deref(), elsewhere.fork_commit.as_deref()), (Some("w2"), None));
    assert!(elsewhere.context.unwrap().contains("Parser done."));
    api.stop(elsewhere.id).await;
    assert_eq!(fork(id, json!({"task": "x", "agent": "codex", "worker_id": "nope"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    // Choosing the machine with the files is the same as not choosing.
    let r = fork(id, json!({"task": "x", "agent": "claude", "model": "claude-opus-5-5", "worker_id": "w"})).await.unwrap();
    let same = api.get_run(r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()).await;
    assert_eq!((same.pinned_worker_id.as_deref(), same.fork_commit.as_deref()), (Some("w"), Some(after)));
    api.stop(same.id).await;

    // With an agent that machine has: a new thread, pinned there, starting from the snapshot.
    let r = fork(id, json!({"task": "add tests", "agent": "claude", "model": "claude-opus-5-5", "permission_mode": "plan"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let fid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let f = api.get_run(fid).await;
    assert_eq!((f.parent_id, f.forked_from), (None, Some(id)));
    assert_eq!(f.model, "claude-opus-5-5");
    assert_eq!(f.permission_mode.as_deref(), Some("plan"));
    assert_eq!(f.isolation, "worktree");
    assert_eq!(f.pinned_worker_id.as_deref(), Some("w"));
    assert_eq!(f.fork_commit.as_deref(), Some(after));
    let ctx = f.context.unwrap();
    assert!(ctx.contains("## User\nbuild the parser") && ctx.contains("Parser done."), "{ctx}");
    assert_eq!(f.task, "add tests");
    // It is listed as a thread, without the transcript.
    let list: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    let mine = list.iter().find(|s| s["id"] == fid.to_string()).expect("fork listed");
    assert!(mine.get("context").is_none());

    // Workers that don't say they can fork never get it.
    assert_eq!(claim("w", json!(["agent", "restore"])).await.unwrap().status(), StatusCode::NO_CONTENT);
    assert_eq!(claim("w", json!(["agent", "restore", "fork"])).await.unwrap().json::<Run>().await.unwrap().id, fid);
    api.finish("w", fid, "succeeded", json!({})).await;

    // A message without a snapshot forks from the repo's HEAD on any machine with the agent.
    let (_, body) = api.create_run("question", "r").await;
    let q: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    claim("w", json!(["agent"])).await.unwrap();
    api.finish("w", q, "succeeded", json!({})).await;
    let r = fork(q, json!({"task": "with codex", "agent": "codex"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let f2: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let f2run = api.get_run(f2).await;
    assert_eq!((f2run.pinned_worker_id, f2run.fork_commit), (None, None));
    env.teardown().await;
}

#[tokio::test]
async fn a_fork_on_another_machine_gets_the_files_sent_over_first() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let agents = json!({"claude": {"version": "1", "signed_in": true}});
    for id in ["w", "w2"] {
        let caps = json!({"repos": [{"name": "r", "path": "/tmp/r"}], "agents": agents, "can_hand_off_files": true});
        let r = api
            .worker(reqwest::Method::POST, "/v1/worker/register")
            .json(&json!({"id": id, "display_name": id, "capabilities": caps, "active_runs": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    let api = &api;
    let fork = |id: Uuid, body: Value| api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/fork")).json(&body).send();
    let claim = |worker: &'static str, kinds: Value| async move {
        let r = api
            .worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": worker, "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": kinds}))
            .send()
            .await
            .unwrap();
        if r.status() == StatusCode::NO_CONTENT { None } else { Some(r.json::<Run>().await.unwrap()) }
    };
    let all = json!(["agent", "restore", "fork", "pr", "integrate", "handoff"]);
    let thread = |id: Uuid| async move {
        api.dev(reqwest::Method::GET, &format!("/v1/runs/{id}/thread")).send().await.unwrap().json::<Vec<Run>>().await.unwrap()
    };
    let after = "89abcdef0123456789abcdef0123456789abcdef";

    let (_, body) = api.create_run("build the parser", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(claim("w", all.clone()).await.unwrap().id, id);
    api.post_events("w", id, json!([
        {"kind": "assistant_text", "payload": {"text": "Parser done."}},
        {"kind": "snapshot", "payload": {"before": after, "after": after, "files": []}},
    ])).await;
    api.finish("w", id, "succeeded", json!({})).await;

    // Forked onto w2: w sends the files over a handoff branch first.
    let r = fork(id, json!({"task": "review it", "agent": "claude", "model": "claude-opus-5-5", "worker_id": "w2"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let fid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let f = api.get_run(fid).await;
    let branch = sidefleet_core::handoff_branch(fid);
    assert_eq!((f.pinned_worker_id.as_deref(), f.fork_commit.as_deref(), f.resume_from_branch.as_deref()), (Some("w2"), None, Some(branch.as_str())));
    // The handoff shows in the thread it sends the files from.
    let t = thread(id).await;
    let h = t.last().unwrap();
    assert_eq!((h.kind.as_str(), h.pinned_worker_id.as_deref(), h.fork_commit.as_deref()), ("handoff", Some("w"), Some(after)));
    assert_eq!(h.context.as_deref(), Some(fid.to_string().as_str()));

    // The fork waits for it; a machine that can't send files never gets the handoff.
    assert!(claim("w2", all.clone()).await.is_none(), "the fork waits for its files");
    assert!(claim("w", json!(["agent", "fork"])).await.is_none());
    let hid = claim("w", all.clone()).await.expect("handoff").id;
    assert_eq!(hid, h.id);
    assert!(claim("w2", all.clone()).await.is_none(), "still sending");
    api.finish("w", hid, "succeeded", json!({"branch": branch})).await;
    let claimed = claim("w2", all.clone()).await.expect("fork");
    assert_eq!((claimed.id, claimed.resume_from_branch.as_deref()), (fid, Some(branch.as_str())));
    api.finish("w2", fid, "succeeded", json!({})).await;

    // A handoff that refused to send (a secret in the files): the fork starts without them, and says why.
    let r = fork(id, json!({"task": "again", "agent": "claude", "model": "claude-opus-5-5", "worker_id": "w2"})).await.unwrap();
    let f2: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let h2 = claim("w", all.clone()).await.expect("handoff").id;
    api.finish("w", h2, "failed", json!({"error": "not sending the files: .env looks like an environment file"})).await;
    let claimed = claim("w2", all.clone()).await.expect("fork");
    assert_eq!((claimed.id, claimed.resume_from_branch), (f2, None));
    let evs = sidefleet_server::db::events_since(&env.pool, f2, 0).await.unwrap();
    let note = evs.iter().find(|e| e.kind == "error").expect("a note on the fork");
    assert!(note.payload["message"].as_str().unwrap().contains(".env looks like an environment file"), "{:?}", note.payload);
    api.finish("w2", f2, "succeeded", json!({})).await;

    // The machine with the files never picks the handoff up: after a while the fork stops waiting.
    let r = fork(id, json!({"task": "fourth", "agent": "claude", "model": "claude-opus-5-5", "worker_id": "w2"})).await.unwrap();
    let f4: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert!(claim("w2", all.clone()).await.is_none());
    sqlx::query("UPDATE runs SET created_at = now() - interval '11 minutes' WHERE kind = 'handoff' AND context = $1")
        .bind(f4.to_string())
        .execute(&env.pool)
        .await
        .unwrap();
    let claimed = claim("w2", all.clone()).await.expect("fork");
    assert_eq!((claimed.id, claimed.resume_from_branch), (f4, None));
    let h4 = thread(id).await.into_iter().rfind(|r| r.kind == "handoff").unwrap();
    assert_eq!(h4.status, RunStatus::Failed, "called off, so w doesn't push for nobody");
    api.finish("w2", f4, "succeeded", json!({})).await;

    // Forks of this thread later don't carry the handoff turns in their transcript.
    let r = fork(id, json!({"task": "third", "agent": "claude", "model": "claude-opus-5-5"})).await.unwrap();
    let f3 = api.get_run(r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()).await;
    let ctx = f3.context.unwrap();
    assert!(ctx.contains("Parser done.") && !ctx.contains("Send the files"), "{ctx}");
    env.teardown().await;
}

#[tokio::test]
async fn a_thread_can_switch_agents_and_the_new_one_gets_the_conversation() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    // `w` has Claude Code and Codex; `solo` only Claude Code.
    for (id, agents) in [("w", json!({"claude": {"version": "1", "signed_in": true}, "codex": {"version": "1"}})), ("solo", json!({"claude": {"version": "1", "signed_in": true}}))] {
        let r = api
            .worker(reqwest::Method::POST, "/v1/worker/register")
            .json(&json!({"id": id, "display_name": id, "capabilities": {"repos": [{"name": id, "path": "/tmp/r"}], "agents": agents}, "active_runs": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    let api = &api;
    let send = |id: Uuid, body: Value| api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/messages")).json(&body).send();
    let claim = |worker: &'static str, kinds: Value| async move {
        let r = api
            .worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": worker, "repos": [worker], "busy_repos": [], "agents": ["claude", "codex"], "kinds": kinds}))
            .send()
            .await
            .unwrap();
        if r.status() == StatusCode::NO_CONTENT { None } else { Some(r.json::<Run>().await.unwrap()) }
    };
    let id_of = |v: Value| -> Uuid { v["id"].as_str().unwrap().parse().unwrap() };
    let all = json!(["agent", "restore", "fork"]);

    let (_, body) = api.create_run("plan the parser", "w").await;
    let root = id_of(body);
    assert_eq!(claim("w", all.clone()).await.unwrap().id, root);
    api.post_events("w", root, json!([
        {"kind": "agent_init", "payload": {"session_id": "sess-claude"}},
        {"kind": "assistant_text", "payload": {"text": "Plan: a recursive descent parser."}},
    ])).await;
    api.finish("w", root, "succeeded", json!({})).await;

    // Validation: unknown agent, a model the agent doesn't take.
    assert_eq!(send(root, json!({"task": "x", "agent": "gemini"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(send(root, json!({"task": "x", "agent": "claude", "model": "gpt-fake"})).await.unwrap().status(), StatusCode::BAD_REQUEST);

    // Switch to Codex: no session to resume; same machine; its default model.
    let r = send(root, json!({"task": "build it", "agent": "codex"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let c1 = id_of(r.json().await.unwrap());
    let run = api.get_run(c1).await;
    assert_eq!((run.agent, run.model.as_str(), run.parent_id), (Agent::Codex, "", Some(root)));
    assert_eq!((run.resume_session_id, run.pinned_worker_id.as_deref()), (None, Some("w")));
    // Claimed, it carries the conversation so far.
    let c = claim("w", all.clone()).await.unwrap();
    assert_eq!((c.id, c.resume_session_id), (c1, None));
    let ctx = c.context.unwrap();
    assert!(ctx.contains("## User\nplan the parser") && ctx.contains("recursive descent"), "{ctx}");
    api.post_events("w", c1, json!([
        {"kind": "agent_init", "payload": {"session_id": "sess-codex"}},
        {"kind": "assistant_text", "payload": {"text": "Built parser.rs."}},
    ])).await;
    api.finish("w", c1, "succeeded", json!({})).await;

    // Without an agent the thread carries on with Codex and its session.
    let c2 = send_message(api, root, "add tests").await;
    let run = api.get_run(c2).await;
    assert_eq!((run.agent, run.resume_session_id.as_deref()), (Agent::Codex, Some("sess-codex")));
    assert!(claim("w", all.clone()).await.unwrap().context.is_none());
    api.finish("w", c2, "succeeded", json!({})).await;

    // Back to Claude: its old session misses Codex's turns, so it gets a transcript instead,
    // and the model it used before. Queued behind a running message, the transcript is written
    // when it is claimed, so it includes that message too.
    let busy = send_message(api, root, "one more thing").await;
    assert_eq!(claim("w", all.clone()).await.unwrap().id, busy);
    let r = send(root, json!({"task": "review it", "agent": "claude"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let back = id_of(r.json().await.unwrap());
    let run = api.get_run(back).await;
    assert_eq!((run.agent, run.model.as_str(), run.resume_session_id), (Agent::Claude, "claude-sonnet-5-5", None));
    api.post_events("w", busy, json!([{"kind": "assistant_text", "payload": {"text": "Did the thing."}}])).await;
    api.finish("w", busy, "succeeded", json!({})).await;
    // A worker from before forks can't pass the transcript on: the message fails with a reason.
    let c = claim("w", json!(["agent"])).await;
    assert!(c.is_none());
    assert_eq!(api.get_run(back).await.status, RunStatus::Failed);
    let r = send(root, json!({"task": "review it", "agent": "claude"})).await.unwrap();
    let back = id_of(r.json().await.unwrap());
    let c = claim("w", all.clone()).await.unwrap();
    assert_eq!((c.id, c.agent, c.resume_session_id), (back, Agent::Claude, None));
    let ctx = c.context.unwrap();
    assert!(ctx.contains("(with Claude Code, then Codex)") && ctx.contains("## Codex\nBuilt parser.rs.") && ctx.contains("Did the thing."), "{ctx}");
    assert_eq!(ctx.matches("## User\nreview it").count(), 1, "the failed try, not the message itself");
    api.post_events("w", back, json!([{"kind": "agent_init", "payload": {"session_id": "sess-claude-2"}}])).await;
    api.finish("w", back, "succeeded", json!({})).await;
    // And Claude carries on with its new session.
    let next = send_message(api, root, "thanks").await;
    assert_eq!(api.get_run(next).await.resume_session_id.as_deref(), Some("sess-claude-2"));
    api.stop(next).await;

    // A machine without the agent can't switch to it: the thread's files are there.
    let (_, body) = api.create_run("hello", "solo").await;
    let solo = id_of(body);
    claim("solo", all.clone()).await.unwrap();
    api.post_events("solo", solo, json!([{"kind": "agent_init", "payload": {"session_id": "s"}}])).await;
    api.finish("solo", solo, "succeeded", json!({})).await;
    let r = send(solo, json!({"task": "x", "agent": "codex"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    assert!(r.text().await.unwrap().contains("solo doesn't have codex"));
    env.teardown().await;
}

#[tokio::test]
async fn threads_can_be_archived_and_come_back_with_a_new_message() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let (_, body) = api.create_run("add a login page", "r").await;
    let root: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, root);
    api.post_events("w1", root, json!([{"kind": "agent_init", "payload": {"session_id": "sess-1"}}])).await;
    api.finish("w1", root, "succeeded", json!({})).await;
    let f1 = send_message(&api, root, "now a logout button").await;
    api.stop(f1).await;

    let list = |archived: bool| {
        let api = &api;
        async move {
            let v: Vec<RunSummary> = api.dev(reqwest::Method::GET, &format!("/v1/runs?archived={archived}")).send().await.unwrap().json().await.unwrap();
            v.into_iter().map(|s| s.run.id).collect::<Vec<_>>()
        }
    };
    let archive = |id: Uuid, archived: bool| {
        api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/archive")).json(&json!({"archived": archived})).send()
    };
    // Any run of the thread names it; the root comes back.
    let r = archive(f1, true).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let got = r.json::<Run>().await.unwrap();
    assert_eq!(got.id, root);
    assert!(got.archived_at.is_some());
    assert_eq!(list(false).await, Vec::<Uuid>::new());
    assert_eq!(list(true).await, vec![root]);

    let r = archive(root, false).await.unwrap();
    assert!(r.json::<Run>().await.unwrap().archived_at.is_none());
    assert_eq!(list(false).await, vec![root]);

    // A new message in an archived thread brings it back.
    archive(root, true).await.unwrap();
    let f2 = send_message(&api, root, "and a test").await;
    assert_eq!(list(false).await, vec![root]);
    assert!(list(true).await.is_empty());
    api.stop(f2).await;

    assert_eq!(archive(Uuid::new_v4(), true).await.unwrap().status(), StatusCode::NOT_FOUND);
    env.teardown().await;
}

#[tokio::test]
async fn pinned_threads_come_first_and_the_limit_keeps_them() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let mut ids = Vec::new();
    for task in ["oldest", "middle", "newest"] {
        let (_, body) = api.create_run(task, "r").await;
        let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
        assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, id);
        api.post_events("w1", id, json!([{"kind": "agent_init", "payload": {"session_id": format!("sess-{task}")}}])).await;
        api.finish("w1", id, "succeeded", json!({})).await;
        ids.push(id);
    }
    let (oldest, middle, newest) = (ids[0], ids[1], ids[2]);
    let list = |limit: i64| {
        let api = &api;
        async move {
            let v: Vec<RunSummary> = api.dev(reqwest::Method::GET, &format!("/v1/runs?limit={limit}")).send().await.unwrap().json().await.unwrap();
            v.into_iter().map(|s| s.run.id).collect::<Vec<_>>()
        }
    };
    let pin = |id: Uuid, pinned: bool| api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/pin")).json(&json!({"pinned": pinned})).send();
    assert_eq!(list(10).await, vec![newest, middle, oldest]);

    let r = pin(oldest, true).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let got = r.json::<Run>().await.unwrap();
    assert_eq!(got.id, oldest);
    let at = got.pinned_at.expect("pinned_at set");
    assert_eq!(list(10).await, vec![oldest, newest, middle]);
    // The list's limit never leaves a pinned thread out.
    assert_eq!(list(1).await, vec![oldest]);
    // Pinning again keeps when it was first pinned.
    assert_eq!(pin(oldest, true).await.unwrap().json::<Run>().await.unwrap().pinned_at, Some(at));

    // A follow-up names the thread too, and the root comes back.
    let f = send_message(&api, middle, "one more thing").await;
    api.stop(f).await;
    let got = pin(f, true).await.unwrap().json::<Run>().await.unwrap();
    assert_eq!(got.id, middle);
    assert_eq!(list(10).await, vec![middle, oldest, newest]);

    assert!(pin(oldest, false).await.unwrap().json::<Run>().await.unwrap().pinned_at.is_none());
    assert_eq!(list(10).await, vec![middle, newest, oldest]);
    assert_eq!(pin(Uuid::new_v4(), true).await.unwrap().status(), StatusCode::NOT_FOUND);
    env.teardown().await;
}

// ---- tool approvals ("Ask me") ----

async fn ask(api: &Api, worker: &str, run: Uuid, body: Value) -> (StatusCode, Value) {
    let r = api
        .worker(reqwest::Method::POST, &format!("/v1/worker/runs/{run}/approvals?worker_id={worker}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let s = r.status();
    (s, r.json().await.unwrap_or(Value::Null))
}

async fn poll_approval(api: &Api, run: Uuid, approval: &str) -> Value {
    let r = api.worker(reqwest::Method::GET, &format!("/v1/worker/runs/{run}/approvals/{approval}")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    r.json().await.unwrap()
}

async fn decide(api: &Api, run: Uuid, approval: &str, verb: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = api.dev(reqwest::Method::POST, &format!("/v1/runs/{run}/approvals/{approval}/{verb}"));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let r = req.send().await.unwrap();
    let s = r.status();
    (s, r.json().await.unwrap_or(Value::Null))
}

async fn pending_in_list(api: &Api, root: Uuid) -> i64 {
    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    list.iter().find(|r| r.run.id == root).unwrap().pending_approvals
}

/// A running "Ask me" run claimed by worker `w`.
async fn running_ask_run(api: &Api) -> Uuid {
    api.register("w", &["r"]).await;
    let id = create_id(api, json!({"task": "t", "model": "claude-sonnet-5-5", "repo": "r", "permission_mode": "ask"})).await;
    let run = api.claim("w", &["r"]).await.unwrap();
    assert_eq!(run.permission_mode.as_deref(), Some("ask"));
    id
}

#[tokio::test]
async fn an_approval_waits_for_one_decision_and_shows_on_the_page() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let id = running_ask_run(&api).await;

    let (s, a) = ask(&api, "w", id, json!({"tool_name": "Bash", "tool_use_id": "toolu_1",
        "input": {"command": "curl -H 'Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz' https://example.com", "description": "fetch"}})).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(a["status"], "pending");
    assert!(!a["input"]["command"].as_str().unwrap().contains("sk-abcdef"), "stored input is redacted: {a}");
    let aid = a["id"].as_str().unwrap().to_string();
    assert_eq!(pending_in_list(&api, id).await, 1, "the sidebar shows the thread waiting on you");

    // The page hears about it live, with a one-line summary.
    let evs = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap();
    let req = evs.iter().find(|e| e.kind == "approval_requested").expect("approval_requested event");
    assert_eq!(req.payload["id"], aid.as_str());
    assert_eq!(req.payload["tool_use_id"], "toolu_1");
    assert!(req.payload["summary"].as_str().unwrap().starts_with("curl"));

    assert_eq!(poll_approval(&api, id, &aid).await["status"], "pending");

    let (s, a) = decide(&api, id, &aid, "approve", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(a["status"], "approved");
    assert_eq!(a["decided_by"], "developer key");
    // Decided once: neither a second approve nor a deny changes it.
    assert_eq!(decide(&api, id, &aid, "approve", None).await.0, StatusCode::CONFLICT);
    assert_eq!(decide(&api, id, &aid, "deny", None).await.0, StatusCode::CONFLICT);
    assert_eq!(poll_approval(&api, id, &aid).await["status"], "approved");
    assert_eq!(pending_in_list(&api, id).await, 0);

    let kinds: Vec<String> = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap().into_iter().map(|e| e.kind).collect();
    assert_eq!(kinds, vec!["status", "status", "approval_requested", "approval_decided"]);

    // A denial tells the agent why: the person's words, or a default.
    let (_, b) = ask(&api, "w", id, json!({"tool_name": "WebFetch", "input": {"url": "https://example.com"}})).await;
    let (s, b) = decide(&api, id, b["id"].as_str().unwrap(), "deny", Some(json!({"message": "use the local docs"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((b["status"].as_str(), b["message"].as_str()), (Some("denied"), Some("use the local docs")));
    let (_, c) = ask(&api, "w", id, json!({"tool_name": "Bash", "input": {"command": "rm -rf build"}})).await;
    let (_, c) = decide(&api, id, c["id"].as_str().unwrap(), "deny", None).await;
    assert!(c["message"].as_str().unwrap().contains("denied"));

    // Approvals are listed per run; unknown ones are 404.
    let list: Vec<Value> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id}/approvals")).send().await.unwrap().json().await.unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(decide(&api, id, &Uuid::new_v4().to_string(), "approve", None).await.0, StatusCode::NOT_FOUND);

    env.teardown().await;
}

#[tokio::test]
async fn an_approval_nobody_answers_in_time_expires() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let id = running_ask_run(&api).await;

    let (_, a) = ask(&api, "w", id, json!({"tool_name": "Bash", "input": {"command": "make"}, "timeout_secs": 1})).await;
    let (_, b) = ask(&api, "w", id, json!({"tool_name": "Bash", "input": {"command": "make test"}, "timeout_secs": 1})).await;
    tokio::time::sleep(Duration::from_millis(1300)).await;

    // The worker asks after the deadline: expired, with a message for the agent.
    let a = poll_approval(&api, id, a["id"].as_str().unwrap()).await;
    assert_eq!(a["status"], "expired");
    assert!(a["message"].as_str().unwrap().contains("Nobody approved"), "{a}");
    // A late approval on the page does not go through either.
    let (s, _) = decide(&api, id, b["id"].as_str().unwrap(), "approve", None).await;
    assert_eq!(s, StatusCode::GONE);
    assert_eq!(poll_approval(&api, id, b["id"].as_str().unwrap()).await["status"], "expired");
    assert_eq!(pending_in_list(&api, id).await, 0);

    env.teardown().await;
}

#[tokio::test]
async fn approvals_end_with_their_run() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let id = running_ask_run(&api).await;

    // A stop cancels what the agent was waiting on, so the worker stops waiting.
    let (_, a) = ask(&api, "w", id, json!({"tool_name": "Bash", "input": {"command": "sleep 1"}})).await;
    let aid = a["id"].as_str().unwrap().to_string();
    api.stop(id).await;
    let a = poll_approval(&api, id, &aid).await;
    assert_eq!(a["status"], "cancelled");
    // Nothing new can be asked once a stop is pending.
    assert_eq!(ask(&api, "w", id, json!({"tool_name": "Bash", "input": {}})).await.0, StatusCode::CONFLICT);

    // Finishing cancels any left pending.
    let id2 = create_id(&api, json!({"task": "t2", "model": "claude-sonnet-5-5", "repo": "r", "permission_mode": "ask"})).await;
    api.finish("w", id, "stopped", json!({})).await;
    api.claim("w", &["r"]).await.unwrap();
    let (_, b) = ask(&api, "w", id2, json!({"tool_name": "Bash", "input": {"command": "ls"}})).await;
    let bid = b["id"].as_str().unwrap().to_string();
    let (s, _) = api.finish("w", id2, "succeeded", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    let (s, body) = decide(&api, id2, &bid, "approve", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let kinds: Vec<String> = sidefleet_server::db::events_since(&env.pool, id2, 0).await.unwrap().into_iter().map(|e| e.kind).collect();
    assert_eq!(kinds, vec!["status", "status", "approval_requested", "approval_decided", "status"]);

    // Only the run's own worker may ask, and only while it runs.
    assert_eq!(ask(&api, "other", id2, json!({"tool_name": "Bash", "input": {}})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(ask(&api, "w", id2, json!({"tool_name": "Bash", "input": {}})).await.0, StatusCode::CONFLICT);

    env.teardown().await;
}

#[tokio::test]
async fn ask_me_is_for_claude_code() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "t", "agent": "codex", "model": "", "repo": "r", "permission_mode": "ask"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    env.teardown().await;
}

#[tokio::test]
async fn the_pull_requests_page_asks_machines_and_shows_what_they_found() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.worker(reqwest::Method::POST, "/v1/worker/register")
        .json(&json!({"id": "w", "display_name": "w", "capabilities": {"repos": [{"name": "r", "path": "/tmp/r", "id": "github.com/o/r"}], "can_manage_prs": true}, "active_runs": []}))
        .send().await.unwrap();
    let hb = || async {
        api.worker(reqwest::Method::POST, "/v1/worker/heartbeat")
            .json(&json!({"id": "w", "capabilities": {"repos": [], "hostname": "w", "os": "linux", "version": "t", "can_manage_prs": true}}))
            .send().await.unwrap().json::<Value>().await.unwrap()
    };
    let page = || async { api.dev(reqwest::Method::GET, "/v1/pull-requests").send().await.unwrap().json::<Value>().await.unwrap() };

    // Nothing asked yet: the machine isn't told to look.
    assert!(hb().await.get("list_pull_requests").is_none());
    let p = page().await;
    assert_eq!((p["machines"][0]["id"].clone(), p["machines"][0]["looking"].clone(), p["prs"].clone()), (json!("w"), json!(false), json!([])));

    // The page asks; the next heartbeat hands it out, once.
    assert_eq!(api.dev(reqwest::Method::POST, "/v1/pull-requests/refresh").send().await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(page().await["machines"][0]["looking"], json!(true));
    assert_eq!(hb().await["list_pull_requests"], json!(true));
    assert!(hb().await.get("list_pull_requests").is_none(), "handed out once");

    // A thread whose pull request is one of them gets linked.
    let (_, body) = api.create_run("Fix the login bug", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("UPDATE runs SET pr = $1 WHERE id = $2").bind(json!({"url": "https://github.com/o/r/pull/2", "number": 2, "state": "open"})).bind(id).execute(&env.pool).await.unwrap();

    let r = api.worker(reqwest::Method::POST, "/v1/worker/pull-requests")
        .json(&json!({"worker_id": "w", "prs": [
            {"url": "https://github.com/o/r/pull/1", "number": 1, "repo": "o/r", "title": "Older", "state": "merged", "updated_at": "2026-11-01T10:00:00Z"},
            {"url": "https://github.com/o/r/pull/2", "number": 2, "repo": "o/r", "title": "Newer", "state": "open", "additions": 5, "updated_at": "2026-11-02T10:00:00Z",
             "checks": {"passed": 1, "failed": 1, "pending": 0, "failing": [{"name": "ci", "url": "javascript:alert(1)"}]}},
            {"url": "javascript:alert(1)", "number": 3, "repo": "o/r", "title": "Bad", "state": "open"}]}))
        .send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let p = page().await;
    assert_eq!(p["machines"][0]["looking"], json!(false));
    assert!(p["machines"][0]["fetched_at"].is_string());
    let prs = p["prs"].as_array().unwrap();
    assert_eq!(prs.iter().map(|x| x["number"].as_i64().unwrap()).collect::<Vec<_>>(), vec![2, 1], "newest first, bad link dropped");
    assert_eq!((prs[0]["machine"].clone(), prs[0]["thread"]["id"].clone(), prs[0]["checks"]["failing"].clone()), (json!("w"), json!(id), json!([{"name": "ci"}])));
    assert!(prs[1]["thread"].is_null());

    // A machine that couldn't look says why.
    api.worker(reqwest::Method::POST, "/v1/worker/pull-requests").json(&json!({"worker_id": "w", "prs": [], "error": "gh isn't signed in"})).send().await.unwrap();
    assert_eq!(page().await["machines"][0]["error"], json!("gh isn't signed in"));
}

#[tokio::test]
async fn pull_request_options_and_merging_need_a_machine_that_can() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let register = |id: &str, can: bool| {
        api.worker(reqwest::Method::POST, "/v1/worker/register")
            .json(&json!({"id": id, "display_name": id, "capabilities": {"repos": [{"name": "r", "path": "/tmp/r"}], "can_manage_prs": can}, "active_runs": []}))
            .send()
    };
    let claim = |id: &str| {
        api.worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": id, "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": ["agent", "pr", "merge"]}))
            .send()
    };
    let post = |path: String, body: Value| api.dev(reqwest::Method::POST, &path).json(&body).send();

    // A thread on a machine that can, and one on a machine that can't.
    let mut threads = vec![];
    for (w, can) in [("new", true), ("old", false)] {
        register(w, can).await.unwrap();
        let (_, body) = api.create_run(&format!("Fix the login bug on {w}\n\nIt loops."), "r").await;
        let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
        assert_eq!(claim(w).await.unwrap().json::<Run>().await.unwrap().id, id);
        api.post_events(w, id, json!([{"kind": "agent_init", "payload": {"session_id": "s"}}])).await;
        api.finish(w, id, "succeeded", json!({})).await;
        threads.push(id);
    }
    let (new, old) = (threads[0], threads[1]);

    // Files left out, a draft, the agent writing it: the request goes as JSON.
    let r = post(format!("/v1/runs/{new}/pr"), json!({"exclude": ["notes.md"], "draft": true})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let pid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let req: sidefleet_core::PrRequest = serde_json::from_str(api.get_run(pid).await.context.as_deref().unwrap()).unwrap();
    assert_eq!((req.exclude, req.draft, req.write, req.title), (vec!["notes.md".to_string()], true, true, None));
    assert_eq!((req.fallback_title.as_str(), req.messages.len()), ("Fix the login bug on new", 1));
    assert_eq!(claim("new").await.unwrap().json::<Run>().await.unwrap().id, pid);
    api.finish("new", pid, "succeeded", json!({})).await;

    // An older machine: a title of your own still works, the rest needs an update.
    let r = post(format!("/v1/runs/{old}/pr"), json!({"exclude": ["notes.md"]})).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("update Sidefleet on old"));
    let r = post(format!("/v1/runs/{old}/pr"), json!({"title": "My title", "body": "Mine."})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let pid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.get_run(pid).await.context.as_deref(), Some("My title\n\nMine."));
    assert_eq!(claim("old").await.unwrap().json::<Run>().await.unwrap().id, pid);
    api.finish("old", pid, "succeeded", json!({})).await;

    // Nonsense is refused.
    assert_eq!(post(format!("/v1/runs/{new}/pr"), json!({"title": "x".repeat(301)})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(post(format!("/v1/runs/{new}/pr/merge"), json!({"method": "octopus"})).await.unwrap().status(), StatusCode::BAD_REQUEST);

    // Merging needs an open pull request, then a machine that can.
    assert_eq!(post(format!("/v1/runs/{new}/pr/merge"), json!({"method": "squash"})).await.unwrap().status(), StatusCode::CONFLICT);
    for (w, id) in [("new", new), ("old", old)] {
        let r = api.worker(reqwest::Method::POST, "/v1/worker/prs")
            .json(&json!({"worker_id": w, "prs": [{"thread": id, "pr": {"url": format!("https://github.com/o/r/pull/{w}"), "number": 7, "state": "open"}}]}))
            .send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
    }
    assert_eq!(post(format!("/v1/runs/{old}/pr/merge"), json!({"method": "squash"})).await.unwrap().status(), StatusCode::CONFLICT);
    let r = post(format!("/v1/runs/{new}/pr/merge"), json!({"method": "rebase"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let mid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let run = api.get_run(mid).await;
    assert_eq!((run.kind.as_str(), run.task.as_str(), run.pinned_worker_id.as_deref()), ("merge", "Rebase and merge pull request #7", Some("new")));
    let m: sidefleet_core::MergeRequest = serde_json::from_str(run.context.as_deref().unwrap()).unwrap();
    assert_eq!((m.method.as_str(), m.url.as_str()), ("rebase", "https://github.com/o/r/pull/new"));
    assert_eq!(claim("new").await.unwrap().json::<Run>().await.unwrap().id, mid);
}

#[tokio::test]
async fn pull_requests_are_opened_on_the_threads_machine_and_kept_on_the_thread() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    let open = |id: Uuid| api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/pr")).send();
    let claim_pr = || {
        api.worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": "w", "repos": ["r"], "busy_repos": [], "agents": ["claude"], "kinds": ["agent", "restore", "fork", "pr"]}))
            .send()
    };

    let (_, body) = api.create_run("Fix the login bug\n\nIt loops forever.", "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(open(id).await.unwrap().status(), StatusCode::CONFLICT, "busy while queued");
    api.claim("w", &["r"]).await.unwrap();
    api.post_events("w", id, json!([{"kind": "agent_init", "payload": {"session_id": "s1"}}])).await;
    api.finish("w", id, "succeeded", json!({})).await;

    // Queued on the thread's machine, titled after the task; only a worker that says it can, gets it.
    let r = open(id).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let pid: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let run = api.get_run(pid).await;
    assert_eq!((run.kind.as_str(), run.parent_id, run.pinned_worker_id.as_deref()), ("pr", Some(id), Some("w")));
    assert!(run.context.as_deref().unwrap().starts_with("Fix the login bug\n\n"));
    assert!(api.claim("w", &["r"]).await.is_none(), "older worker must not run it as a task");
    assert_eq!(claim_pr().await.unwrap().json::<Run>().await.unwrap().id, pid);

    let report = |state: &str| {
        api.worker(reqwest::Method::POST, "/v1/worker/prs")
            .json(&json!({"worker_id": "w", "prs": [{"thread": id, "pr": {"url": "https://github.com/o/r/pull/7", "number": 7, "state": state}}]}))
            .send()
    };
    assert_eq!(report("open").await.unwrap().status(), StatusCode::NO_CONTENT);
    api.finish("w", pid, "succeeded", json!({})).await;
    let listed = |runs: Vec<Value>| runs.into_iter().find(|r| r["id"] == json!(id)).unwrap()["pr"].clone();
    let runs: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(listed(runs), json!({"url": "https://github.com/o/r/pull/7", "number": 7, "state": "open"}));
    assert_eq!(api.get_run(pid).await.task, "Open a pull request");

    // The machine is asked to look again once it's due, not on every heartbeat.
    let hb = || async {
        api.worker(reqwest::Method::POST, "/v1/worker/heartbeat")
            .json(&json!({"id": "w", "capabilities": {"repos": [], "hostname": "w", "os": "linux", "version": "t"}}))
            .send().await.unwrap().json::<Value>().await.unwrap()
    };
    assert!(hb().await.get("check_prs").is_none(), "just reported");
    sqlx::query("UPDATE runs SET pr_checked_at = now() - interval '10 minutes'").execute(&env.pool).await.unwrap();
    assert_eq!(hb().await["check_prs"], json!([{"thread": id, "url": "https://github.com/o/r/pull/7"}]));
    assert!(hb().await.get("check_prs").is_none(), "handed out once");

    // What the machine saw is kept, minus links that aren't https; running checks are looked at again sooner.
    let rich = json!({"url": "https://github.com/o/r/pull/7", "number": 7, "state": "open", "title": "Fix the login bug", "base": "main", "draft": true,
        "review": "changes_requested", "conflicts": true, "checks": {"passed": 2, "failed": 1, "pending": 1,
        "failing": [{"name": "test", "url": "javascript:alert(1)"}]}});
    let r = api.worker(reqwest::Method::POST, "/v1/worker/prs").json(&json!({"worker_id": "w", "prs": [{"thread": id, "pr": rich}]})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let runs: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    let pr = listed(runs);
    assert_eq!((pr["title"].clone(), pr["draft"].clone(), pr["review"].clone(), pr["conflicts"].clone()), (json!("Fix the login bug"), json!(true), json!("changes_requested"), json!(true)));
    assert_eq!(pr["checks"]["failing"], json!([{"name": "test"}]));
    sqlx::query("UPDATE runs SET pr_checked_at = now() - interval '90 seconds'").execute(&env.pool).await.unwrap();
    assert_eq!(hb().await["check_prs"][0]["thread"], json!(id), "checks running: due after a minute");

    // Asked for from the page: due on the next heartbeat, once per half minute.
    let check = || api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/pr/check")).send();
    assert_eq!(check().await.unwrap().status(), StatusCode::ACCEPTED);
    assert!(hb().await.get("check_prs").is_none(), "just checked");
    sqlx::query("UPDATE runs SET pr_checked_at = now() - interval '40 seconds'").execute(&env.pool).await.unwrap();
    assert_eq!(check().await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(hb().await["check_prs"][0]["thread"], json!(id));
    report("merged").await.unwrap();
    sqlx::query("UPDATE runs SET pr_checked_at = now() - interval '10 minutes'").execute(&env.pool).await.unwrap();
    assert!(hb().await.get("check_prs").is_none(), "merged ones aren't checked again");
    let runs: Vec<Value> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(listed(runs)["state"], "merged");
    assert_eq!(api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/pr/check")).send().await.unwrap().status(), StatusCode::CONFLICT, "nothing open to check");

    // Nonsense is refused.
    let r = api.worker(reqwest::Method::POST, "/v1/worker/prs")
        .json(&json!({"worker_id": "w", "prs": [{"thread": id, "pr": {"url": "javascript:alert(1)", "number": 7, "state": "open"}}]}))
        .send().await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // In-place tasks have no branch of their own.
    let r = api.dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "inplace", "model": "claude-haiku-5-5", "repo": "r", "isolation": "checkout"}))
        .send().await.unwrap();
    let ip: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    api.claim("w", &["r"]).await.unwrap();
    api.finish("w", ip, "succeeded", json!({})).await;
    let r = open(ip).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("in the checkout"));
    env.teardown().await;
}

/// A claim held open for up to `wait_secs`, started in the background.
fn claim_waiting(env: &TestEnv, worker: &str, wait_secs: u64) -> tokio::task::JoinHandle<Option<Run>> {
    let (api, worker) = (Api::new(&env.base_url), worker.to_string());
    tokio::spawn(async move {
        let r = api
            .worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": worker, "repos": ["r"], "busy_repos": [], "wait_secs": wait_secs}))
            .send()
            .await
            .unwrap();
        match r.status() {
            StatusCode::NO_CONTENT => None,
            StatusCode::OK => Some(r.json().await.unwrap()),
            s => panic!("unexpected claim status {s}: {}", r.text().await.unwrap()),
        }
    })
}

#[tokio::test]
async fn a_waiting_claim_takes_work_as_soon_as_it_is_queued() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w", &["r"]).await;
    // Well under the claim's 5s recheck, so only a wake-up gets the run there in time.
    let soon = Duration::from_millis(1500);

    // Nothing arrives: 204 once the wait is over, not before.
    let t = std::time::Instant::now();
    assert!(claim_waiting(&env, "w", 2).await.unwrap().is_none());
    assert!(t.elapsed() >= Duration::from_secs(2), "answered after {:?}", t.elapsed());
    assert!(t.elapsed() < Duration::from_secs(4), "answered after {:?}", t.elapsed());

    // A new task.
    let waiting = claim_waiting(&env, "w", 20);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = std::time::Instant::now();
    let id = create_id(&api, json!({"task": "go", "model": "claude-sonnet-5-5", "repo": "r"})).await;
    let run = tokio::time::timeout(soon, waiting).await.expect("claimed soon after it was queued").unwrap().unwrap();
    assert_eq!(run.id, id);
    assert!(t.elapsed() < soon);

    // A reply queued behind the running turn: claimable, and claimed, once that turn finishes.
    api.post_events("w", id, json!([{"kind": "agent_init", "payload": {"session_id": "s1"}}])).await;
    let reply = send_message(&api, id, "and a test").await;
    let waiting = claim_waiting(&env, "w", 20);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "the reply must wait for the running turn");
    api.finish("w", id, "succeeded", json!({"session_id": "s1"})).await;
    let run = tokio::time::timeout(soon, waiting).await.expect("claimed soon after the turn finished").unwrap().unwrap();
    assert_eq!(run.id, reply);
    assert_eq!(run.resume_session_id.as_deref(), Some("s1"));

    // A reply to a finished thread.
    api.finish("w", reply, "succeeded", json!({"session_id": "s1"})).await;
    let waiting = claim_waiting(&env, "w", 20);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let next = send_message(&api, id, "one more").await;
    let run = tokio::time::timeout(soon, waiting).await.expect("claimed soon after it was sent").unwrap().unwrap();
    assert_eq!(run.id, next);
    env.teardown().await;
}

#[tokio::test]
async fn every_response_carries_a_request_id_for_the_logs() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let r = api.dev(reqwest::Method::GET, &format!("/v1/runs/{}", Uuid::new_v4())).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let id = r.headers().get("x-request-id").expect("request id").to_str().unwrap();
    assert!(Uuid::parse_str(id).is_ok(), "{id}");
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "run not found");
    // A caller's own id is kept, so a client can tie its logs to ours.
    let r = api.dev(reqwest::Method::GET, "/v1/workers").header("x-request-id", "abc-123").send().await.unwrap();
    assert_eq!(r.headers().get("x-request-id").unwrap(), "abc-123");
}

// ---- start later ----

#[tokio::test]
async fn a_task_scheduled_for_later_waits_for_its_time_or_start_now() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;
    let create = |start_at: Value| {
        api.dev(reqwest::Method::POST, "/v1/runs")
            .json(&json!({"task": "nightly cleanup", "model": "claude-haiku-5-5", "repo": "r", "start_at": start_at}))
            .send()
    };
    let id_of = |v: Value| -> Uuid { v["id"].as_str().unwrap().parse().unwrap() };

    // Too far ahead, or not a time.
    let far = chrono::Utc::now() + chrono::Duration::days(31);
    assert_eq!(create(json!(far)).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(create(json!("tomorrow")).await.unwrap().status(), StatusCode::UNPROCESSABLE_ENTITY);

    // A time already past (a slow phone) starts now.
    let r = create(json!(chrono::Utc::now() - chrono::Duration::seconds(5))).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let past = id_of(r.json().await.unwrap());
    assert!(api.get_run(past).await.start_at.is_none());
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, past);
    api.finish("w1", past, "succeeded", json!({})).await;

    // Tomorrow: no machine takes it, and the list and summary say when it starts.
    let tomorrow = chrono::Utc::now() + chrono::Duration::days(1);
    let r = create(json!(tomorrow)).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let later = id_of(r.json().await.unwrap());
    let run = api.get_run(later).await;
    assert_eq!(run.status, RunStatus::Queued);
    assert_eq!(run.start_at.map(|t| t.timestamp()), Some(tomorrow.timestamp()));
    assert!(api.claim("w1", &["r"]).await.is_none(), "a scheduled task was claimed early");
    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert!(list.iter().any(|s| s.run.id == later && s.run.start_at.is_some()));
    let summary: Value = api.dev(reqwest::Method::GET, &format!("/v1/runs/{later}/summary")).send().await.unwrap().json().await.unwrap();
    assert!(summary["start_at"].is_string());

    // Start now: claimable at once.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{later}/start-now")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r.json::<Run>().await.unwrap().start_at.is_none());
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, later);
    // Once it runs, start-now changes nothing.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{later}/start-now")).send().await.unwrap();
    assert_eq!(r.json::<Run>().await.unwrap().status, RunStatus::Running);
    api.finish("w1", later, "succeeded", json!({})).await;

    // In two seconds: claimed once the time comes.
    let r = create(json!(chrono::Utc::now() + chrono::Duration::seconds(2))).await.unwrap();
    let soon = id_of(r.json().await.unwrap());
    assert!(api.claim("w1", &["r"]).await.is_none());
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(api.claim("w1", &["r"]).await.unwrap().id, soon);
    api.finish("w1", soon, "succeeded", json!({})).await;

    // Stop cancels one that hasn't started.
    let cancelled = id_of(create(json!(tomorrow)).await.unwrap().json().await.unwrap());
    assert_eq!(api.stop(cancelled).await.status, RunStatus::Stopped);
    assert!(api.claim("w1", &["r"]).await.is_none());

    env.teardown().await;
}

#[tokio::test]
async fn a_machine_makes_a_new_project_and_lists_it_at_once() {
    let env = TestEnv::start().await;
    let api = &Api::new(&env.base_url);
    let register = |root: Option<&str>| {
        let caps = json!({"repos": [{"name": "old", "path": "/code/old", "id": "github.com/o/old"}], "new_repos_root": root});
        api.worker(reqwest::Method::POST, "/v1/worker/register").json(&json!({"id": "w", "display_name": "w", "capabilities": caps, "active_runs": []})).send()
    };
    let ask = |body: Value| api.dev(reqwest::Method::POST, "/v1/workers/w/new-repos").json(&body).send();
    let claim = || async {
        api.worker(reqwest::Method::POST, "/v1/worker/claim")
            .json(&json!({"worker_id": "w", "repos": [], "agents": ["claude"], "kinds": ["agent", "new_repo"]}))
            .send().await.unwrap()
    };

    // A machine too old to make projects is told so.
    register(None).await.unwrap();
    assert_eq!(ask(json!({"name": "my-app"})).await.unwrap().status(), StatusCode::CONFLICT);
    register(Some("/code")).await.unwrap();

    // Names and URLs are checked before any machine sees them.
    assert_eq!(ask(json!({"name": "../etc"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(ask(json!({"url": "file:///etc"})).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(ask(json!({"url": "--upload-pack=x"})).await.unwrap().status(), StatusCode::BAD_REQUEST);

    let r = ask(json!({"name": "my-app"})).await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let id = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(ask(json!({"name": "My-App"})).await.unwrap().status(), StatusCode::CONFLICT, "the same name twice at once");
    let status = || async { api.dev(reqwest::Method::GET, &format!("/v1/new-repos/{id}")).send().await.unwrap().json::<Value>().await.unwrap() };
    assert_eq!(status().await["status"], "pending");

    // A machine with no repos yet still takes it with its claim, once.
    let c = claim().await;
    assert_eq!(c.status(), StatusCode::ACCEPTED);
    let jobs = c.json::<Value>().await.unwrap();
    assert_eq!(jobs["new_repos"][0]["name"], "my-app");
    assert_eq!(jobs["new_repos"][0]["kind"], "init");
    assert_eq!(claim().await.status(), StatusCode::NO_CONTENT);
    assert_eq!(status().await["status"], "running");

    // A clone named after its URL goes out with the next heartbeat when no claim takes it.
    let r = ask(json!({"url": "git@github.com:o/tools.git"})).await.unwrap();
    let clone_id = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let hb = api.worker(reqwest::Method::POST, "/v1/worker/heartbeat")
        .json(&json!({"id": "w", "capabilities": {"repos": [{"name": "old", "path": "/code/old", "id": "github.com/o/old"}], "new_repos_root": "/code"}}))
        .send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(hb["new_repos"][0]["name"], "tools");
    assert_eq!(hb["new_repos"][0]["url"], "git@github.com:o/tools.git");

    // The org has chosen repos, so a new one joins them.
    api.dev(reqwest::Method::PUT, "/v1/repos").json(&json!({"added": ["github.com/o/old"]})).send().await.unwrap();
    let done = api.worker(reqwest::Method::POST, &format!("/v1/worker/new-repos/{id}"))
        .json(&json!({"worker_id": "w", "repo": {"name": "my-app", "path": "/code/my-app", "id": "my-app"}, "warning": "no first commit"}))
        .send().await.unwrap();
    assert_eq!(done.status(), StatusCode::NO_CONTENT);
    let s = status().await;
    assert_eq!((s["status"].clone(), s["repo"].clone(), s["path"].clone(), s["warning"].clone()), (json!("done"), json!("my-app"), json!("/code/my-app"), json!("no first commit")));
    let workers = api.dev(reqwest::Method::GET, "/v1/workers").send().await.unwrap().json::<Value>().await.unwrap();
    let repos: Vec<&str> = workers[0]["capabilities"]["repos"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(repos, ["old", "my-app"]);
    let added = api.dev(reqwest::Method::GET, "/v1/repos").send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(added["added"], json!(["github.com/o/old", "my-app"]));

    // A failed clone says why.
    api.worker(reqwest::Method::POST, &format!("/v1/worker/new-repos/{clone_id}"))
        .json(&json!({"worker_id": "w", "error": "Permission denied (publickey)."}))
        .send().await.unwrap();
    let s = api.dev(reqwest::Method::GET, &format!("/v1/new-repos/{clone_id}")).send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!((s["status"].clone(), s["error"].clone()), (json!("failed"), json!("Permission denied (publickey).")));
}

// ---- cross-model review ----

async fn register_review_worker(api: &Api, id: &str, repos: &[&str], agents: &[Agent], signed_out: &[Agent]) {
    let mut caps = Capabilities {
        repos: repos
            .iter()
            .map(|r| RepoInfo { name: r.to_string(), path: format!("/tmp/{r}"), id: String::new(), commands: vec![], last_commit_at: None })
            .collect(),
        ..Default::default()
    };
    for &a in agents {
        match a {
            Agent::Claude => caps.agents.claude = Some(sidefleet_core::ClaudeAgent::default()),
            Agent::Codex => caps.agents.codex = Some(sidefleet_core::CodexAgent::default()),
            Agent::Opencode => caps.agents.opencode = Some(sidefleet_core::OpencodeAgent::default()),
            Agent::Antigravity => caps.agents.antigravity = Some(sidefleet_core::AntigravityAgent::default()),
        }
    }
    for &a in signed_out {
        caps.signed_out.push(sidefleet_core::SignedOut {
            agent: a,
            since: chrono::Utc::now(),
            message: "Not logged in".into(),
        });
    }
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/register")
        .json(&json!({"id": id, "display_name": id, "capabilities": caps, "active_runs": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

async fn claim_with_agents(api: &Api, worker: &str, repos: &[&str], agents: &[&str]) -> Option<Run> {
    let r = api
        .worker(reqwest::Method::POST, "/v1/worker/claim")
        .json(&json!({"worker_id": worker, "repos": repos, "busy_repos": [], "agents": agents, "kinds": ["agent", "fork"]}))
        .send()
        .await
        .unwrap();
    match r.status() {
        StatusCode::NO_CONTENT => None,
        StatusCode::OK => Some(r.json().await.unwrap()),
        s => panic!("unexpected claim status {s}: {}", r.text().await.unwrap()),
    }
}

async fn inbox_items(api: &Api) -> Vec<Value> {
    let body: Value = api.dev(reqwest::Method::GET, "/v1/inbox").send().await.unwrap().json().await.unwrap();
    body["items"].as_array().cloned().unwrap_or_default()
}

fn verdict_reply(verdict: &str, summary: &str) -> Value {
    let text = format!(
        "Reviewed the diff.\n```json\n{{\"verdict\": \"{verdict}\", \"summary\": \"{summary}\", \"reasons\": [\"Checked tests\"], \"checks\": [{{\"name\": \"cargo test\", \"ok\": true, \"note\": \"passed\"}}]}}\n```"
    );
    json!({"result": text})
}

#[tokio::test]
async fn cross_model_review_off_queues_nothing() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;

    let (s, body) = api.create_run("build it", "r").await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();

    let claimed = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(claimed.id, id);
    api.finish("w1", id, "succeeded", json!({"result": "done"})).await;

    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 1);
    assert!(claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.is_none());

    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(list[0].run.id, id);
    assert!(list[0].review.is_none());

    env.teardown().await;
}

#[tokio::test]
async fn cross_model_review_auto_runs_codex_and_notifies_with_verdict() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;
    // Initialise inbox viewer so subsequent waiting items show up.
    assert!(inbox_items(&api).await.is_empty());

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "add login", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let root_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();

    // Claim and finish the Claude work run.
    let work = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(work.id, root_id);
    api.post_events("w1", root_id, json!([{"kind": "agent_init", "payload": {"session_id": "s-claude"}}])).await;
    let (s, _) = api.finish("w1", root_id, "succeeded", json!({"result": "added login"})).await;
    assert_eq!(s, StatusCode::OK);

    // A Codex review follow-up is queued in the thread, pinned to w1, with review_of set.
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{root_id}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 2);
    let rev = &thread[1];
    assert_eq!(rev.agent, Agent::Codex);
    assert_eq!(rev.review_of, Some(root_id));
    assert_eq!(rev.pinned_worker_id.as_deref(), Some("w1"));
    assert_eq!(rev.status, RunStatus::Queued);

    // The inbox must not list the thread while the review is queued or running.
    assert!(inbox_items(&api).await.is_empty(), "inbox must stay empty while review is queued");
    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(list[0].review.as_ref().unwrap()["state"], "queued");
    assert_eq!(list[0].review.as_ref().unwrap()["agent"], "codex");

    // Claim the review run and verify it gets the handoff context.
    let claimed_rev = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(claimed_rev.id, rev.id);
    assert!(claimed_rev.context.as_deref().is_some_and(|c| c.contains("add login")));
    assert!(inbox_items(&api).await.is_empty(), "inbox must stay empty while review is running");

    // Finish the review with a ship verdict.
    let (s, finished_rev) = api.finish("w1", rev.id, "succeeded", verdict_reply("ship", "Ready to go")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(finished_rev["verdict"]["verdict"], "ship");
    assert_eq!(finished_rev["verdict"]["summary"], "Ready to go");

    // Review runs are never reviewed.
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{root_id}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 2);

    // review_verdict event was recorded on the review run.
    let evs = sidefleet_server::db::events_since(&env.pool, rev.id, 0).await.unwrap();
    let v_ev = evs.iter().find(|e| e.kind == "review_verdict").expect("review_verdict event");
    assert_eq!(v_ev.payload["verdict"], "ship");
    assert_eq!(v_ev.payload["review_of"], json!(root_id));
    assert_eq!(v_ev.payload["agent"], "codex");

    // The inbox now lists the thread with review_ship.
    let items = inbox_items(&api).await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], json!(root_id));
    assert_eq!(items[0]["reason"], "review_ship");
    assert_eq!(items[0]["label"], "Reviewed: ready to ship");

    // List summary shows done + verdict, review_of, and stale = false.
    let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(list[0].review.as_ref().unwrap()["state"], "done");
    assert_eq!(list[0].review.as_ref().unwrap()["verdict"]["verdict"], "ship");
    assert_eq!(list[0].review.as_ref().unwrap()["review_of"], json!(root_id));
    assert_eq!(list[0].review.as_ref().unwrap()["stale"], false);

    // Check fix and start_over verdicts too.
    for (verdict, expected_reason) in [("fix", "review_fix"), ("start_over", "review_start_over")] {
        let r = api
            .dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/messages"))
            .json(&json!({"task": "address feedback", "agent": "claude"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        // A newer work run makes the previous verdict stale until a fresh review replaces it.
        let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
        assert_eq!(list[0].review.as_ref().unwrap()["stale"], true);
        let w = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        api.finish("w1", w.id, "succeeded", json!({"result": "updated"})).await;
        let rv = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        assert_eq!(rv.review_of, Some(w.id));
        api.finish("w1", rv.id, "succeeded", verdict_reply(verdict, "needs work")).await;
        let list: Vec<RunSummary> = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
        assert_eq!(list[0].review.as_ref().unwrap()["review_of"], json!(w.id));
        assert_eq!(list[0].review.as_ref().unwrap()["stale"], false);
        let items = inbox_items(&api).await;
        let item = items.iter().find(|i| i["id"] == json!(root_id)).expect("thread in inbox");
        assert_eq!(item["reason"], expected_reason);
    }

    env.teardown().await;
}

#[tokio::test]
async fn project_setting_applies_by_default_and_off_on_run_beats_it() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex, Agent::Antigravity], &[]).await;

    // Set project review to auto with a custom pairing (claude -> antigravity).
    let r = api
        .dev(reqwest::Method::PUT, "/v1/project-settings")
        .json(&json!({"repo": "r", "review": "auto", "pairing": {"claude": "antigravity"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Run without review field inherits project setting and pairing.
    let (s, body) = api.create_run("inherit project review", "r").await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    let id1: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    let run1 = api.get_run(id1).await;
    assert_eq!(run1.review, Some(json!({"agent": null})));
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex", "antigravity"]).await.unwrap();
    api.finish("w1", id1, "succeeded", json!({"result": "done"})).await;

    let thread1: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id1}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread1.len(), 2);
    assert_eq!(thread1[1].agent, Agent::Antigravity);
    assert_eq!(thread1[1].review_of, Some(id1));
    let rev1 = claim_with_agents(&api, "w1", &["r"], &["claude", "codex", "antigravity"]).await.unwrap();
    api.finish("w1", rev1.id, "succeeded", verdict_reply("ship", "ok")).await;

    // Run with review: "off" beats the project setting.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "skip review", "agent": "claude", "model": "sonnet", "repo": "r", "review": "off"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let id2: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert!(api.get_run(id2).await.review.is_none());
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex", "antigravity"]).await.unwrap();
    api.finish("w1", id2, "succeeded", json!({"result": "done"})).await;

    let thread2: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id2}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread2.len(), 1);

    env.teardown().await;
}

#[tokio::test]
async fn auto_review_cap_stops_fourth_review_and_records_skip_while_manual_still_works() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "work 1", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let root_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();

    // Three work runs + three automatic reviews.
    for i in 1..=3 {
        if i > 1 {
            let r = api
                .dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/messages"))
                .json(&json!({"task": format!("work {i}"), "agent": "claude"}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::ACCEPTED);
        }
        let work = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        assert_eq!(work.agent, Agent::Claude);
        api.finish("w1", work.id, "succeeded", json!({"result": "done"})).await;

        let rev = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        assert_eq!(rev.agent, Agent::Codex);
        assert_eq!(rev.review_of, Some(work.id));
        api.finish("w1", rev.id, "succeeded", verdict_reply("fix", "try again")).await;
        // Finishing a review never queues another review.
        assert!(claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.is_none());
    }

    // Fourth work run hits MAX_AUTO_REVIEWS = 3: no automatic review, records review_skipped (cap).
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/messages"))
        .json(&json!({"task": "work 4", "agent": "claude"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let work4 = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", work4.id, "succeeded", json!({"result": "done 4"})).await;
    assert!(claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.is_none());

    let evs = sidefleet_server::db::events_since(&env.pool, work4.id, 0).await.unwrap();
    let skip = evs.iter().find(|e| e.kind == "review_skipped").expect("review_skipped event");
    assert_eq!(skip.payload["reason"], "cap");
    assert_eq!(skip.payload["wanted"], "codex");

    // Manual "Review now" is still allowed after the auto cap, up to MAX_REVIEWS = 6.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/review")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let manual = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(manual.review_of, Some(work4.id));
    api.finish("w1", manual.id, "succeeded", verdict_reply("ship", "good now")).await;

    env.teardown().await;
}

#[tokio::test]
async fn reviewer_fallback_and_skip_when_no_other_agent() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    assert!(inbox_items(&api).await.is_empty());

    // Machine 1 has Claude + Antigravity (no Codex): Claude run falls back to Antigravity.
    register_review_worker(&api, "w-fb", &["r1"], &[Agent::Claude, Agent::Antigravity], &[]).await;
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "task 1", "agent": "claude", "model": "sonnet", "repo": "r1", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let id1: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w-fb", &["r1"], &["claude", "antigravity"]).await.unwrap();
    api.finish("w-fb", id1, "succeeded", json!({"result": "ok"})).await;

    let thread1: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id1}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread1.len(), 2);
    assert_eq!(thread1[1].agent, Agent::Antigravity);
    let rev_evs = sidefleet_server::db::events_since(&env.pool, thread1[1].id, 0).await.unwrap();
    let started = rev_evs.iter().find(|e| e.kind == "review_started").expect("review_started event");
    assert_eq!(started.payload["fell_back"], true);
    assert_eq!(started.payload["wanted"], "codex");
    assert_eq!(started.payload["agent"], "antigravity");

    // Machine 2 has Claude + signed-out Codex: no other agent available -> review_skipped, waits as finished.
    register_review_worker(&api, "w-solo", &["r2"], &[Agent::Claude, Agent::Codex], &[Agent::Codex]).await;
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "task 2", "agent": "claude", "model": "sonnet", "repo": "r2", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let id2: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w-solo", &["r2"], &["claude"]).await.unwrap();
    api.finish("w-solo", id2, "succeeded", json!({"result": "ok"})).await;

    let thread2: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id2}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread2.len(), 1);
    let evs2 = sidefleet_server::db::events_since(&env.pool, id2, 0).await.unwrap();
    let skip = evs2.iter().find(|e| e.kind == "review_skipped").expect("review_skipped event");
    assert_eq!(skip.payload["reason"], "no_other_agent");
    assert_eq!(skip.payload["wanted"], "codex");
    assert_eq!(skip.payload["machine"], "w-solo");

    let items = inbox_items(&api).await;
    let item = items.iter().find(|i| i["id"] == json!(id2)).expect("skipped thread waits in inbox");
    assert_eq!(item["reason"], "finished");

    env.teardown().await;
}

#[tokio::test]
async fn queued_user_reply_prevents_automatic_review() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "first", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.post_events("w1", id, json!([{"kind": "agent_init", "payload": {"session_id": "s1"}}])).await;

    // Person queues a reply before the work run finishes.
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{id}/messages"))
        .json(&json!({"task": "also change X"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let reply_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();

    api.finish("w1", id, "succeeded", json!({"result": "done first"})).await;

    // No review was queued; the next run is the user's reply.
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 2);
    assert_eq!(thread[1].id, reply_id);
    assert!(thread[1].review_of.is_none());

    env.teardown().await;
}

#[tokio::test]
async fn manual_review_endpoint_and_settings_endpoints() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;

    // Start a run with review off.
    let (s, body) = api.create_run("manual review test", "r").await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();

    // 409 while the thread is still running.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/review")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);

    api.finish("w1", id, "succeeded", json!({"result": "done"})).await;

    // 400 when naming the work agent or an agent missing on the machine.
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{id}/review"))
        .json(&json!({"agent": "claude"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{id}/review"))
        .json(&json!({"agent": "opencode"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // 202 on a finished thread with review off; does not change the thread's setting.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/review")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let rev_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let rev = api.get_run(rev_id).await;
    assert_eq!(rev.agent, Agent::Codex);
    assert_eq!(rev.review_of, Some(id));
    assert!(api.get_run(id).await.review.is_none());

    // PUT /v1/runs/:id/review works with any run id in the thread and validates input.
    let r = api
        .dev(reqwest::Method::PUT, &format!("/v1/runs/{rev_id}/review"))
        .json(&json!({"review": "auto"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let updated: Run = r.json().await.unwrap();
    assert_eq!(updated.id, id);
    assert_eq!(updated.review, Some(json!({"agent": null})));

    let r = api
        .dev(reqwest::Method::PUT, &format!("/v1/runs/{id}/review"))
        .json(&json!({"review": {"agent": "codex", "model": "gpt-6", "effort": "high"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.json::<Run>().await.unwrap().review, Some(json!({"agent": "codex", "model": "gpt-6", "effort": "high"})));

    let r = api
        .dev(reqwest::Method::PUT, &format!("/v1/runs/{id}/review"))
        .json(&json!({"review": "bogus"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    let r = api
        .dev(reqwest::Method::PUT, &format!("/v1/runs/{id}/review"))
        .json(&json!({"review": "off"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r.json::<Run>().await.unwrap().review.is_none());

    // GET / PUT /v1/project-settings and validation errors.
    let list: Value = api.dev(reqwest::Method::GET, "/v1/project-settings").send().await.unwrap().json().await.unwrap();
    assert_eq!(list, json!([]));

    let r = api
        .dev(reqwest::Method::PUT, "/v1/project-settings")
        .json(&json!({"repo": "r", "review": {"agent": "codex", "model": "", "effort": "medium"}, "pairing": {"claude": "codex", "codex": "claude"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let list: Value = r.json().await.unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["repo"], "r");
    assert_eq!(list[0]["review"]["agent"], "codex");
    assert_eq!(list[0]["pairing"]["claude"], "codex");

    // Validation errors: empty repo, self-pairing, unknown agent, invalid model, invalid effort.
    for bad in [
        json!({"repo": "", "review": "auto"}),
        json!({"repo": "r", "review": "auto", "pairing": {"claude": "claude"}}),
        json!({"repo": "r", "review": "auto", "pairing": {"claude": "nope"}}),
        json!({"repo": "r", "review": {"agent": "claude", "model": "gpt-9"}}),
        json!({"repo": "r", "review": {"agent": "opencode", "effort": "high"}}),
    ] {
        let r = api.dev(reqwest::Method::PUT, "/v1/project-settings").json(&bad).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "expected 400 for {bad}");
    }

    // Resetting review to off with no pairing removes the row.
    let r = api
        .dev(reqwest::Method::PUT, "/v1/project-settings")
        .json(&json!({"repo": "r", "review": "off"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.json::<Value>().await.unwrap(), json!([]));

    env.teardown().await;
}

#[tokio::test]
async fn work_run_with_review_sends_no_push_or_chat_update_until_verdict() {
    use axum::{body::Bytes, extract::OriginalUri, http::HeaderMap, routing::post, Router};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use p256::elliptic_curve::sec1::ToEncodedPoint;
    use sidefleet_server::push::{generate_private_key, Vapid, DEFAULT_SUBJECT};

    let key = generate_private_key();
    let env = TestEnv::start_with(|c| {
        c.vapid = Some(Vapid::from_private_key(&key, DEFAULT_SUBJECT).unwrap());
    })
    .await;
    env.state.inbox.allow_any_push_host(true);
    env.state.inbox.set_push_delay(Duration::from_millis(250));
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;

    // Stand-in push service.
    let (push_tx, mut pushes) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let push_app = Router::new().route(
        "/{*path}",
        post(move |_uri: OriginalUri, _headers: HeaderMap, body: Bytes| {
            let push_tx = push_tx.clone();
            async move {
                let _ = push_tx.send(body.to_vec());
                StatusCode::CREATED
            }
        }),
    );
    let push_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let push_url = format!("http://{}/push/phone", push_l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(push_l, push_app).await.unwrap() });

    let secret = p256::SecretKey::random(&mut rand::rngs::OsRng);
    let auth: [u8; 16] = rand::random();
    let sub = json!({
        "endpoint": push_url,
        "keys": {
            "p256dh": URL_SAFE_NO_PAD.encode(secret.public_key().to_encoded_point(false).as_bytes()),
            "auth": URL_SAFE_NO_PAD.encode(auth),
        }
    });
    assert_eq!(api.dev(reqwest::Method::POST, "/v1/push/subscriptions").json(&sub).send().await.unwrap().status(), StatusCode::CREATED);

    // Stand-in webhook for chat updates.
    let (hook_tx, mut hooks) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let hook_app = Router::new().route(
        "/hook",
        post(move |body: Bytes| {
            let hook_tx = hook_tx.clone();
            async move {
                if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                    let _ = hook_tx.send(v);
                }
                StatusCode::OK
            }
        }),
    );
    let hook_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://{}/hook", hook_l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(hook_l, hook_app).await.unwrap() });

    let tok: Value = api
        .dev(reqwest::Method::POST, "/v1/api-tokens")
        .json(&json!({"name": "bot", "scope": "tasks"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tok_id = tok["id"].as_str().unwrap();
    let r = api
        .dev(reqwest::Method::PUT, &format!("/v1/api-tokens/{tok_id}/updates"))
        .json(&json!({"kind": "webhook", "url": hook_url, "all_tasks": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Start and finish a work run with auto review.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "ship feature", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let root_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", root_id, "succeeded", json!({"result": "done"})).await;

    // Wait past push delay: neither a Finished push nor a chat update may go out for the work run.
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(pushes.try_recv().is_err(), "no push should go out while review is queued");
    assert!(hooks.try_recv().is_err(), "no chat update should go out while review is queued");

    // Finish the review with ship verdict -> exactly one push and one chat update with the verdict.
    let rev = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(rev.review_of, Some(root_id));
    api.finish("w1", rev.id, "succeeded", verdict_reply("ship", "Looks great")).await;

    let push_body = tokio::time::timeout(Duration::from_secs(5), pushes.recv()).await.expect("verdict push").unwrap();
    let plain = web_push_native::decrypt(push_body, &secret, web_push_native::Auth::from_slice(&auth)).unwrap();
    let msg: Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(msg["reason"], "review_ship");
    assert_eq!(msg["label"], "Reviewed: ready to ship");

    let hook = tokio::time::timeout(Duration::from_secs(5), hooks.recv()).await.expect("verdict chat update").unwrap();
    assert_eq!(hook["event_type"], "task.finished");
    let text = hook["text"].as_str().unwrap();
    assert!(text.contains("Reviewed: ready to ship"), "{text}");
    assert!(!text.contains("send the findings back"), "ship should not offer to send findings back: {text}");

    // Stopped review still sends a chat update since the work run's update was skipped.
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/messages"))
        .json(&json!({"task": "second pass"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let w2 = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", w2.id, "succeeded", json!({"result": "done 2"})).await;
    let rev2 = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", rev2.id, "stopped", json!({"reason": "stopped"})).await;
    let hook2 = tokio::time::timeout(Duration::from_secs(5), hooks.recv()).await.expect("stopped review chat update").unwrap();
    assert_eq!(hook2["event_type"], "task.finished");
    assert!(hook2["text"].as_str().unwrap().contains("didn't finish"), "{}", hook2["text"]);

    env.teardown().await;
}

#[tokio::test]
async fn failed_stopped_and_unknown_reviews_wait_as_finished_and_failed_work_is_not_reviewed() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;
    assert!(inbox_items(&api).await.is_empty());

    // A failed work run is never reviewed.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "broken", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let failed_work: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", failed_work, "failed", json!({"error": "boom"})).await;
    let thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{failed_work}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(thread.len(), 1);
    // Manual review on a thread whose latest work run failed -> 409.
    assert_eq!(api.dev(reqwest::Method::POST, &format!("/v1/runs/{failed_work}/review")).send().await.unwrap().status(), StatusCode::CONFLICT);

    // Three work runs whose reviews end failed, stopped, or with an unknown verdict: all wait as finished.
    for (outcome, result, expect_verdict) in [
        ("failed", json!({"error": "crash"}), None),
        ("stopped", json!({"reason": "stopped"}), None),
        ("succeeded", json!({"result": "just plain prose without json"}), Some("unknown")),
    ] {
        let r = api
            .dev(reqwest::Method::POST, "/v1/runs")
            .json(&json!({"task": format!("case {outcome}"), "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
            .send()
            .await
            .unwrap();
        let root: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
        claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        api.finish("w1", root, "succeeded", json!({"result": "ok"})).await;
        let rev = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        let (_, finished) = api.finish("w1", rev.id, outcome, result).await;
        assert_eq!(finished["verdict"]["verdict"].as_str(), expect_verdict);
        let items = inbox_items(&api).await;
        let item = items.iter().find(|i| i["id"] == json!(root)).expect("waits in inbox");
        assert_eq!(item["reason"], "finished", "case {outcome}");
    }

    env.teardown().await;
}

#[tokio::test]
async fn replies_after_review_keep_work_agent_mode_session_and_pr_excludes_prompt() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let mut caps = Capabilities {
        repos: vec![RepoInfo { name: "r".into(), path: "/tmp/r".into(), id: String::new(), commands: vec![], last_commit_at: None }],
        can_manage_prs: true,
        ..Default::default()
    };
    caps.agents.claude = Some(sidefleet_core::ClaudeAgent::default());
    caps.agents.codex = Some(sidefleet_core::CodexAgent::default());
    assert_eq!(
        api.worker(reqwest::Method::POST, "/v1/worker/register")
            .json(&json!({"id": "w1", "display_name": "w1", "capabilities": caps, "active_runs": []}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    // Start an "ask" + failover Claude run with opus/high and review: auto.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({
            "task": "implement OAuth login with PKCE",
            "agent": "claude",
            "model": "opus",
            "effort": "high",
            "repo": "r",
            "permission_mode": "ask",
            "failover": true,
            "review": "auto"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let root_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();

    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.post_events("w1", root_id, json!([{"kind": "agent_init", "payload": {"session_id": "sess-claude-1"}}])).await;
    api.finish("w1", root_id, "succeeded", json!({"result": "done"})).await;

    // Review run gets plan (since Codex can't ask), failover=false, and includes the user's task in its prompt.
    let rev = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(rev.agent, Agent::Codex);
    assert_eq!(rev.permission_mode.as_deref(), Some("plan"));
    assert!(!rev.failover, "review runs must not fail over");
    assert!(rev.task.contains("implement OAuth login with PKCE"), "task missing from review prompt: {}", rev.task);
    api.finish("w1", rev.id, "succeeded", verdict_reply("fix", "fix edge case")).await;

    // Plain reply after the review goes back to Claude (not Codex), keeps opus/high/ask/failover, and resumes sess-claude-1.
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/messages"))
        .json(&json!({"task": "fix the edge case"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let reply_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let reply = api.get_run(reply_id).await;
    assert_eq!(reply.agent, Agent::Claude);
    assert_eq!(reply.model, "opus");
    assert_eq!(reply.effort.as_deref(), Some("high"));
    assert_eq!(reply.permission_mode.as_deref(), Some("ask"));
    assert!(reply.failover);
    assert_eq!(reply.resume_session_id.as_deref(), Some("sess-claude-1"));
    api.stop(reply_id).await;

    // PR messages exclude the review prompt.
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/pr")).json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let pr_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let pr_req: sidefleet_core::PrRequest = serde_json::from_str(api.get_run(pr_id).await.context.as_deref().unwrap()).unwrap();
    assert_eq!(pr_req.messages, vec!["implement OAuth login with PKCE", "fix the edge case"]);
    api.stop(pr_id).await;

    // Forks inherit the project's review setting.
    assert_eq!(
        api.dev(reqwest::Method::PUT, "/v1/project-settings")
            .json(&json!({"repo": "r", "review": "auto"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{root_id}/fork"))
        .json(&json!({"task": "forked work", "agent": "claude", "model": "sonnet"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let fork_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(api.get_run(fork_id).await.review, Some(json!({"agent": null})));
    api.stop(fork_id).await;

    // Archiving a running task skips automatic review and stays archived.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "archived task", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let arch_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert_eq!(
        api.dev(reqwest::Method::POST, &format!("/v1/runs/{arch_id}/archive"))
            .json(&json!({"archived": true}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    api.finish("w1", arch_id, "succeeded", json!({"result": "done"})).await;
    let arch_thread: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{arch_id}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(arch_thread.len(), 1);
    assert!(api.get_run(arch_id).await.archived_at.is_some());

    // Snoozing a running task does not get cleared when the automatic review queues.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "snoozed task", "agent": "claude", "model": "sonnet", "repo": "r", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let snz_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    let until = chrono::Utc::now() + chrono::Duration::hours(2);
    assert_eq!(
        api.dev(reqwest::Method::POST, &format!("/v1/runs/{snz_id}/snooze"))
            .json(&json!({"until": until}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    api.finish("w1", snz_id, "succeeded", json!({"result": "done"})).await;
    assert!(api.get_run(snz_id).await.snoozed_until.is_some(), "review queueing must not clear snooze");

    env.teardown().await;
}

#[tokio::test]
async fn review_handles_failover_signed_out_usage_limit_and_suspension() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    assert!(inbox_items(&api).await.is_empty());

    // 1. Review run on a failover thread never fails over; mid-run sign-out fails instead of requeueing.
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex, Agent::Antigravity], &[]).await;
    register_review_worker(&api, "w2", &["r"], &[Agent::Claude, Agent::Codex, Agent::Antigravity], &[]).await;

    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "failover task", "agent": "claude", "model": "sonnet", "repo": "r", "failover": true, "review": "auto"}))
        .send()
        .await
        .unwrap();
    let root1: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", root1, "succeeded", json!({"result": "ok"})).await;
    let rev1 = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    assert!(!rev1.failover);

    // Worker w1 stops heart-beating while running rev1: rev1 becomes failed, NOT moved into a work run.
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '2 minutes' WHERE id = 'w1'")
        .execute(&env.pool)
        .await
        .unwrap();
    sidefleet_server::db::reap_orphaned_runs(&env.pool, 90).await.unwrap();
    assert_eq!(api.get_run(rev1.id).await.status, RunStatus::Failed);
    let t1: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{root1}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(t1.len(), 2, "no moved replacement run should be created for a review");

    // Bring w1 back online, manually start a Codex review, and report signed_out mid-run -> fails (not requeued!).
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex, Agent::Antigravity], &[]).await;
    let r = api
        .dev(reqwest::Method::POST, &format!("/v1/runs/{root1}/review"))
        .json(&json!({"agent": "codex"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let rev2 = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    let r = api
        .worker(reqwest::Method::POST, &format!("/v1/worker/runs/{}/finish?worker_id=w1", rev2.id))
        .json(&json!({"status": "failed", "signed_out": "Not logged in"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let finished_rev2: Run = r.json().await.unwrap();
    assert_eq!(finished_rev2.status, RunStatus::Failed, "signed-out review must fail, not requeue");
    let items = inbox_items(&api).await;
    assert_eq!(items.iter().find(|i| i["id"] == json!(root1)).unwrap()["reason"], "finished");

    // 2. Signed-out Codex on w1 now falls back to Antigravity for the next task.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "signed out fallback", "agent": "claude", "model": "sonnet", "repo": "r", "worker_id": "w1", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let root2: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude"]).await.unwrap();
    api.finish("w1", root2, "succeeded", json!({"result": "ok"})).await;
    let t2: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{root2}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(t2.len(), 2);
    assert_eq!(t2[1].agent, Agent::Antigravity);
    let evs = sidefleet_server::db::events_since(&env.pool, t2[1].id, 0).await.unwrap();
    assert!(evs.iter().any(|e| e.kind == "review_started" && e.payload["fell_back"] == true && e.payload["wanted"] == "codex"));

    // 3. Usage-limited Codex on w2 falls back to Antigravity.
    sqlx::query(
        "INSERT INTO worker_limits (org_id, worker_id, agent, until)
         VALUES ((SELECT org_id FROM workers WHERE id = 'w2' LIMIT 1), 'w2', 'codex', now() + interval '1 hour')",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "limit fallback", "agent": "claude", "model": "sonnet", "repo": "r", "worker_id": "w2", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let root3: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w2", &["r"], &["claude"]).await.unwrap();
    api.finish("w2", root3, "succeeded", json!({"result": "ok"})).await;
    let t3: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{root3}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(t3.len(), 2);
    assert_eq!(t3[1].agent, Agent::Antigravity);

    // 4. Suspended Antigravity on w2 leaves no other agent (Codex is limited, Antigravity suspended) -> skipped.
    sqlx::query("UPDATE agents SET suspended_at = now() WHERE worker_id = 'w2' AND kind = 'antigravity'")
        .execute(&env.pool)
        .await
        .unwrap();
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "suspended skip", "agent": "claude", "model": "sonnet", "repo": "r", "worker_id": "w2", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let root4: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w2", &["r"], &["claude"]).await.unwrap();
    api.finish("w2", root4, "succeeded", json!({"result": "ok"})).await;
    let t4: Vec<Run> = api.dev(reqwest::Method::GET, &format!("/v1/runs/{root4}/thread")).send().await.unwrap().json().await.unwrap();
    assert_eq!(t4.len(), 1);
    let evs4 = sidefleet_server::db::events_since(&env.pool, root4, 0).await.unwrap();
    assert!(evs4.iter().any(|e| e.kind == "review_skipped" && e.payload["reason"] == "no_other_agent"));

    env.teardown().await;
}

#[tokio::test]
async fn manual_review_cap_teammate_authz_token_scope_and_live_sse_skip() {
    // Part A: MAX_REVIEWS = 6 cap, tasks-token full-access check on PUT /review, and live SSE skip event.
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    register_review_worker(&api, "w1", &["r"], &[Agent::Claude, Agent::Codex], &[]).await;
    register_review_worker(&api, "solo", &["r-solo"], &[Agent::Claude], &[]).await;

    // Live SSE receives review_skipped before end.
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "sse skip", "agent": "claude", "model": "sonnet", "repo": "r-solo", "review": "auto"}))
        .send()
        .await
        .unwrap();
    let solo_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let mut sse = Sse::open(&api, solo_id, None).await;
    assert_eq!(sse.next_event(Duration::from_secs(2)).await.unwrap().kind, "status");
    claim_with_agents(&api, "solo", &["r-solo"], &["claude"]).await.unwrap();
    assert_eq!(sse.next_event(Duration::from_secs(2)).await.unwrap().kind, "status");
    api.finish("solo", solo_id, "succeeded", json!({"result": "done"})).await;
    let mut saw_skip = false;
    while let Some(ev) = sse.next_event(Duration::from_secs(2)).await {
        if ev.kind == "review_skipped" {
            saw_skip = true;
        }
    }
    assert!(saw_skip, "live SSE stream must deliver review_skipped before end");

    // 409 at MAX_REVIEWS (6).
    let (s, body) = api.create_run("cap test", "r").await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let root: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
    api.finish("w1", root, "succeeded", json!({"result": "done"})).await;
    for _ in 0..sidefleet_server::review::MAX_REVIEWS {
        let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{root}/review")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        let rv = claim_with_agents(&api, "w1", &["r"], &["claude", "codex"]).await.unwrap();
        api.finish("w1", rv.id, "succeeded", verdict_reply("fix", "again")).await;
    }
    assert_eq!(api.dev(reqwest::Method::POST, &format!("/v1/runs/{root}/review")).send().await.unwrap().status(), StatusCode::CONFLICT);

    // A `tasks`-scoped API token cannot turn on reviews on a bypassPermissions thread (turning off is allowed).
    let r = api
        .dev(reqwest::Method::POST, "/v1/runs")
        .json(&json!({"task": "full access", "agent": "claude", "model": "sonnet", "repo": "r", "permission_mode": "bypassPermissions"}))
        .send()
        .await
        .unwrap();
    let full_id: Uuid = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let tok: Value = api
        .dev(reqwest::Method::POST, "/v1/api-tokens")
        .json(&json!({"name": "t", "scope": "tasks"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bearer = tok["token"].as_str().unwrap();
    let r = Client::new()
        .put(format!("{}/v1/runs/{full_id}/review", env.base_url))
        .bearer_auth(bearer)
        .json(&json!({"review": "auto"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = Client::new()
        .put(format!("{}/v1/runs/{full_id}/review", env.base_url))
        .bearer_auth(bearer)
        .json(&json!({"review": "off"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    env.teardown().await;

    // Part B: 403 on a teammate's thread in hosted mode.
    let env = TestEnv::start_hosted().await;
    let alice = env.github_login("alice").await;
    let bob = env.github_login("bob").await;
    let c = Client::new();
    let team: Value = c
        .post(format!("{}/v1/orgs", env.base_url))
        .header("cookie", format!("sf_session={alice}"))
        .json(&json!({"name": "team"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let org_id = team["id"].as_str().unwrap();
    assert_eq!(
        c.post(format!("{}/v1/orgs/{org_id}/members", env.base_url))
            .header("cookie", format!("sf_session={alice}"))
            .json(&json!({"login": "bob", "role": "member"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let run_id: Uuid = c
        .post(format!("{}/v1/runs", env.base_url))
        .header("cookie", format!("sf_session={alice}"))
        .header("x-sidefleet-org", org_id)
        .json(&json!({"task": "alice's task", "agent": "claude", "model": "sonnet", "repo": "r"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let r = c
        .put(format!("{}/v1/runs/{run_id}/review", env.base_url))
        .header("cookie", format!("sf_session={bob}"))
        .header("x-sidefleet-org", org_id)
        .json(&json!({"review": "auto"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = c
        .post(format!("{}/v1/runs/{run_id}/review", env.base_url))
        .header("cookie", format!("sf_session={bob}"))
        .header("x-sidefleet-org", org_id)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    env.teardown().await;
}

#[tokio::test]
async fn thread_events_returns_all_runs_in_order() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    api.register("w1", &["r"]).await;

    let first = create_id(&api, json!({"task": "first", "model": "claude-sonnet-5-5", "repo": "r"})).await;
    let _ = api.claim("w1", &["r"]).await.unwrap();
    api.post_events("w1", first, json!([
        {"kind": "agent_init", "payload": {"model": "claude-sonnet-5-5", "session_id": "s1"}},
        {"kind": "assistant_text", "payload": {"text": "first reply"}},
    ])).await;
    api.finish("w1", first, "succeeded", json!({"session_id": "s1"})).await;

    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{first}/messages"))
        .json(&json!({"task": "second"}))
        .send().await.unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let second = api.claim("w1", &["r"]).await.unwrap().id;
    api.post_events("w1", second, json!([
        {"kind": "assistant_text", "payload": {"text": "second reply"}},
    ])).await;
    api.finish("w1", second, "succeeded", json!({"session_id": "s1"})).await;

    // Works from either the root or a follow-up id, in run and sequence order.
    for id in [first, second] {
        let events: Vec<sidefleet_core::RunEvent> = api
            .dev(reqwest::Method::GET, &format!("/v1/runs/{id}/thread/events"))
            .send().await.unwrap()
            .json().await.unwrap();
        let first_events: Vec<_> = events.iter().filter(|e| e.run_id == first).collect();
        let second_events: Vec<_> = events.iter().filter(|e| e.run_id == second).collect();
        assert!(!first_events.is_empty());
        assert!(!second_events.is_empty());
        assert!(first_events.windows(2).all(|w| w[0].seq < w[1].seq));
        assert!(second_events.windows(2).all(|w| w[0].seq < w[1].seq));
        let last_first = events.iter().rposition(|e| e.run_id == first).unwrap();
        let first_second = events.iter().position(|e| e.run_id == second).unwrap();
        assert!(last_first < first_second, "root events precede follow-up events");
        assert!(first_events.iter().any(|e| e.kind == "assistant_text" && e.payload["text"] == "first reply"));
        assert!(second_events.iter().any(|e| e.kind == "assistant_text" && e.payload["text"] == "second reply"));
    }

    let r = api.dev(reqwest::Method::GET, &format!("/v1/runs/{}/thread/events", Uuid::new_v4()))
        .send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    env.teardown().await;
}

/// A thread's topic names it everywhere; the message it started with stays as it was.
#[tokio::test]
async fn a_thread_gets_a_topic() {
    let env = TestEnv::start().await;
    let api = Api::new(&env.base_url);
    let task = "When I log in from my phone it sends me back to the sign-in page.\n\nCan you find out why?";
    api.register("w1", &["r"]).await;
    let (_, body) = api.create_run(task, "r").await;
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert!(api.claim("w1", &["r"]).await.unwrap().title.is_none());

    let (s, _) = api.post_events("w1", id, json!([{"kind": "title", "payload": {"title": " \"Fix the phone login loop.\"\nmore", "extra": 1}}])).await;
    assert_eq!(s, StatusCode::OK);
    let run = api.get_run(id).await;
    assert_eq!((run.title.as_deref(), run.task.as_str()), (Some("Fix the phone login loop"), task));
    let list: Value = api.dev(reqwest::Method::GET, "/v1/runs").send().await.unwrap().json().await.unwrap();
    assert_eq!(list[0]["title"], "Fix the phone login loop");
    assert_eq!(list[0]["task"], task);
    let events: Value = api.dev(reqwest::Method::GET, &format!("/v1/runs/{id}/thread/events")).send().await.unwrap().json().await.unwrap();
    let stored: Vec<&Value> = events.as_array().unwrap().iter().filter(|e| e["kind"] == "title").collect();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0]["payload"], json!({"title": "Fix the phone login loop"}));

    // An empty one changes nothing, nor does one from a follow-up.
    api.post_events("w1", id, json!([{"kind": "title", "payload": {"title": " "}}, {"kind": "agent_init", "payload": {"session_id": "s1"}}])).await;
    api.finish("w1", id, "succeeded", json!({"session_id": "s1"})).await;
    let inbox: Value = api.dev(reqwest::Method::GET, "/v1/inbox").send().await.unwrap().json().await.unwrap();
    assert!(inbox.to_string().contains("Fix the phone login loop"), "{inbox}");
    let r = api.dev(reqwest::Method::POST, &format!("/v1/runs/{id}/messages")).json(&json!({"task": "try again"})).send().await.unwrap();
    assert!(r.status().is_success());
    let next = api.claim("w1", &["r"]).await.expect("the follow-up");
    api.post_events("w1", next.id, json!([{"kind": "title", "payload": {"title": "Something else"}}])).await;
    assert!(api.get_run(next.id).await.title.is_none());
    assert_eq!(api.get_run(id).await.title.as_deref(), Some("Fix the phone login loop"));
    env.teardown().await;
}
