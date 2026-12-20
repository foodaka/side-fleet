//! End to end: real worker loop against an in-process control plane and the
//! fake agents (Claude Code and Codex; no opencode). Needs Postgres (docker compose up -d).

use std::time::Duration;

use sidefleet_core::{Run, RunEvent, RunStatus};
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};
use sidefleet_worker::worker::{run as run_worker, WorkerConfig};
use futures::StreamExt;
use reqwest::Client;
use serde_json::json;
use uuid::Uuid;

fn git_init(dir: &std::path::Path) {
    let run = |args: &[&str]| {
        let st = std::process::Command::new("git")
            .arg("-C").arg(dir).args(args)
            .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
            .output().unwrap();
        assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("README.md"), "demo\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "init"]);
}

fn fixture(name: &str) -> String {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .to_string_lossy()
        .to_string()
}

fn fake_bin() -> String {
    fixture("fake_claude.sh")
}

/// What the fake agent prints that [`firewall`] takes for an attack.
const FIREWALL_BAIT: &str = "../../etc/shadow";

/// What a stand-in [`firewall`] reads of a request body.
#[derive(Clone, Copy, PartialEq)]
enum Firewall {
    /// The bytes as sent, as the hosting provider's in front of app.sidefleet.xyz does:
    /// a gzipped body gets through whatever it holds.
    RawBody,
    /// The body unzipped too: what gets through is up to the worker's fallback.
    Unzipped,
}

/// A stand-in for a web application firewall in front of the control plane: it
/// passes requests through to `target`, but answers any whose body holds
/// [`FIREWALL_BAIT`] with a 403 HTML page, as a hosting provider's would.
async fn firewall(target: &str, reads: Firewall) -> String {
    use axum::{body::Body, extract::{Request, State}, http::StatusCode, response::{IntoResponse, Response}};
    async fn pass(State((target, reads)): State<(String, Firewall)>, req: Request) -> Response {
        let (parts, body) = req.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let mut seen = body.to_vec();
        if reads == Firewall::Unzipped && parts.headers.get("content-encoding").is_some_and(|v| v == "gzip") {
            seen.clear();
            std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&body[..]), &mut seen).unwrap();
        }
        if seen.windows(FIREWALL_BAIT.len()).any(|w| w == FIREWALL_BAIT.as_bytes()) {
            let page = "<!DOCTYPE html><html><head><title>Blocked</title></head><body><p>Request ID: test-1234</p></body></html>";
            return (StatusCode::FORBIDDEN, [("content-type", "text/html")], page).into_response();
        }
        let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
        let mut out = Client::new().request(parts.method, format!("{target}{path}")).body(body);
        for (k, v) in parts.headers.iter().filter(|(k, _)| *k != "host") {
            out = out.header(k, v);
        }
        let r = out.send().await.unwrap();
        let mut resp = Response::new(Body::from(Vec::new()));
        *resp.status_mut() = r.status();
        if let Some(ct) = r.headers().get("content-type") {
            resp.headers_mut().insert("content-type", ct.clone());
        }
        *resp.body_mut() = Body::from(r.bytes().await.unwrap());
        resp
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().fallback(pass).with_state((target.to_string(), reads));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

struct Harness {
    env: TestEnv,
    http: Client,
    _repos: tempfile::TempDir,
    worker: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Harness {
    async fn start(max_runs: usize) -> Harness {
        Self::start_with(max_runs, None).await
    }

    /// The worker reaches the control plane through [`firewall`].
    async fn start_behind_firewall(max_runs: usize, reads: Firewall) -> Harness {
        Self::start_with(max_runs, Some(reads)).await
    }

    async fn start_with(max_runs: usize, behind: Option<Firewall>) -> Harness {
        let env = TestEnv::start().await;
        let repos = tempfile::tempdir().unwrap();
        // `demo` is a real git repo (worktrees work); `group/other` only looks like one (fallback path).
        std::fs::create_dir_all(repos.path().join("demo")).unwrap();
        git_init(&repos.path().join("demo"));
        std::fs::create_dir_all(repos.path().join("group/other/.git")).unwrap();
        let cfg = WorkerConfig {
            control_url: match behind {
                Some(reads) => firewall(&env.base_url, reads).await,
                None => env.base_url.clone(),
            },
            token: WORKER_TOKEN.into(),
            worker_id: "test-worker".into(),
            display_name: "Test Worker".into(),
            repos_root: repos.path().to_path_buf(),
            claude_bin: fake_bin(),
            codex_bin: fixture("fake_codex.sh"),
            opencode_bin: "/nonexistent/opencode".into(),
            antigravity_bin: "/nonexistent/agy".into(),
            permission_mode: "acceptEdits".into(),
            max_turns: None,
            extra_args: vec![],
            poll_interval: Duration::from_millis(200),
            heartbeat_interval: Duration::from_secs(15),
            check_sign_in: true,
            scan_depth: 2,
            max_runs: Some(max_runs),
            parallel: 2,
            worktrees_dir: repos.path().join(".worktrees"),
            version: "test-build".into(),
            allow_remote_update: false,
            // Never run: the fake agent talks to the worker's socket itself.
            approval_exe: Some("/nonexistent/sidefleet".into()),
            approval_timeout: Duration::from_secs(20),
            env_file: None,
        };
        let worker = tokio::spawn(run_worker(cfg));
        let h = Harness { env, http: Client::new(), _repos: repos, worker };
        // Wait for registration.
        for _ in 0..50 {
            let ws: Vec<serde_json::Value> = h.dev_get("/v1/workers").await;
            if !ws.is_empty() {
                let caps = &ws[0]["capabilities"];
                assert_eq!(caps["agents"]["claude"]["version"], "9.9.9");
                assert_eq!(caps["agents"]["claude"]["signed_in"], true, "{caps}");
                let names: Vec<&str> = caps["repos"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
                assert_eq!(names, vec!["demo", "group/other"]);
                return h;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("worker never registered");
    }

    async fn dev_get<T: serde::de::DeserializeOwned>(&self, path: &str) -> T {
        self.http.get(format!("{}{path}", self.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap()
    }

    async fn create(&self, task: &str, repo: &str) -> Uuid {
        self.create_with(task, repo, "claude", "claude-haiku-5-5").await
    }

    async fn create_with(&self, task: &str, repo: &str, agent: &str, model: &str) -> Uuid {
        let r = self
            .http
            .post(format!("{}/v1/runs", self.env.base_url))
            .bearer_auth(DEV_KEY)
            .json(&json!({"task": task, "agent": agent, "model": model, "repo": repo}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 202);
        r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()
    }

    async fn wait_status(&self, id: Uuid, want: RunStatus, timeout: Duration) -> Run {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let run: Run = self.dev_get(&format!("/v1/runs/{id}")).await;
            if run.status == want {
                return run;
            }
            assert!(tokio::time::Instant::now() < deadline, "run {id} is {:?}, wanted {want:?}", run.status);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Collect SSE events (as RunEvent) until the stream ends or `timeout` passes.
    async fn sse_collect(&self, id: Uuid, timeout: Duration) -> Vec<(RunEvent, std::time::Instant)> {
        let r = self
            .http
            .get(format!("{}/v1/runs/{id}/events", self.env.base_url))
            .bearer_auth(DEV_KEY)
            .send()
            .await
            .unwrap();
        let mut stream = r.bytes_stream();
        let mut buf = String::new();
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let chunk = match tokio::time::timeout(remaining, stream.next()).await {
                Ok(Some(Ok(b))) => b,
                _ => break,
            };
            buf.push_str(&String::from_utf8_lossy(&chunk));
            let mut ended = false;
            while let Some(idx) = buf.find("\n\n") {
                let frame = buf[..idx].to_string();
                buf = buf[idx + 2..].to_string();
                let mut name = "message";
                let mut data = String::new();
                for line in frame.lines() {
                    if let Some(v) = line.strip_prefix("event:") {
                        name = v.trim();
                    } else if let Some(v) = line.strip_prefix("data:") {
                        data.push_str(v.trim());
                    }
                }
                if name == "end" {
                    ended = true;
                } else if let Ok(ev) = serde_json::from_str::<RunEvent>(&data) {
                    out.push((ev, std::time::Instant::now()));
                }
            }
            if ended {
                break;
            }
        }
        out
    }

    async fn teardown(self) {
        self.worker.abort();
        self.env.teardown().await;
    }
}

#[tokio::test]
async fn worker_claims_runs_and_streams_narration_live() {
    let h = Harness::start(2).await;

    // A run for a repo the worker does not have stays queued.
    let other = h.create("ignored", "missing-repo").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(h.wait_status(other, RunStatus::Queued, Duration::from_secs(1)).await.status, RunStatus::Queued);

    let id = h.create("summarise the repo", "demo").await;
    let collector = tokio::spawn({
        let http = h.http.clone();
        let base = h.env.base_url.clone();
        async move {
            // Same logic as sse_collect but owned, so it runs concurrently with the run.
            let r = http.get(format!("{base}/v1/runs/{id}/events")).bearer_auth(DEV_KEY).send().await.unwrap();
            let mut stream = r.bytes_stream();
            let mut buf = String::new();
            let mut out: Vec<(RunEvent, std::time::Instant)> = Vec::new();
            let mut live: Vec<String> = Vec::new();
            'outer: while let Ok(Some(Ok(b))) = tokio::time::timeout(Duration::from_secs(15), stream.next()).await {
                buf.push_str(&String::from_utf8_lossy(&b));
                while let Some(idx) = buf.find("\n\n") {
                    let frame = buf[..idx].to_string();
                    buf = buf[idx + 2..].to_string();
                    if frame.lines().any(|l| l.trim() == "event: end" || l.trim() == "event:end") {
                        break 'outer;
                    }
                    let is_live = frame.lines().any(|l| l.strip_prefix("event:").is_some_and(|n| n.trim() == "assistant_live"));
                    for line in frame.lines() {
                        if let Some(d) = line.strip_prefix("data:") {
                            if is_live {
                                let v: serde_json::Value = serde_json::from_str(d.trim()).unwrap();
                                live.push(v["payload"]["text"].as_str().unwrap().to_string());
                            } else if let Ok(ev) = serde_json::from_str::<RunEvent>(d.trim()) {
                                out.push((ev, std::time::Instant::now()));
                            }
                        }
                    }
                }
            }
            (out, live)
        }
    });

    let run = h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    assert_eq!(run.worker_id.as_deref(), Some("test-worker"));
    assert!(run.started_at.is_some() && run.finished_at.is_some());
    assert!(run.result.unwrap()["result"].as_str().unwrap().contains("Model was claude-haiku-5-5"));

    let (events, live) = collector.await.unwrap();
    // The last message streamed to the page as it was written, ahead of the stored one.
    let last = "The working tree has one untracked file.";
    assert!(live.iter().any(|t| t.len() > "The working ".len()), "{live:?}");
    assert!(live.iter().all(|t| last.starts_with(t.as_str())), "{live:?}");
    let kinds: Vec<&str> = events.iter().map(|(e, _)| e.kind.as_str()).collect();
    assert!(kinds.contains(&"stderr"), "{kinds:?}");
    // stderr interleaving relative to stdout is inherently unordered; check the stdout-derived order.
    let ordered: Vec<&str> = kinds.iter().copied().filter(|k| *k != "stderr").collect();
    assert_eq!(
        ordered,
        vec![
            "status", "status", "workspace", "started", "agent_init", "assistant_text", "tool_use", "tool_result",
            "assistant_text", "result", "snapshot", "status"
        ],
        "{kinds:?}"
    );
    // The task ran in its own worktree on its own branch, not in the checkout.
    let ws = &events.iter().find(|(e, _)| e.kind == "workspace").unwrap().0.payload;
    assert_eq!(ws["mode"], "worktree");
    let branch = ws["branch"].as_str().unwrap();
    assert!(branch.starts_with("sidefleet/"), "{ws}");
    let wt_path = std::path::PathBuf::from(ws["path"].as_str().unwrap());
    assert!(wt_path.join(".git").exists(), "worktree exists at {}", wt_path.display());
    assert!(wt_path.starts_with(h._repos.path().join(".worktrees")));
    let started = &events.iter().find(|(e, _)| e.kind == "started").unwrap().0.payload;
    assert_eq!(started["cwd"], ws["path"], "agent cwd is the worktree");
    let out = std::process::Command::new("git").arg("-C").arg(h._repos.path().join("demo")).args(["branch", "--list", branch]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains(branch), "branch exists in the repo");
    // Seqs are consecutive from 0.
    for (i, (e, _)) in events.iter().enumerate() {
        assert_eq!(e.seq, i as i64);
    }
    // Live delivery: each event reached the browser-side subscriber within a second of being produced.
    for (e, received_at) in &events {
        let produced = e.at;
        let received = chrono::Utc::now() - chrono::Duration::from_std(received_at.elapsed()).unwrap();
        let lag = (received - produced).num_milliseconds();
        assert!(lag < 1000, "event {} ({}) arrived {lag}ms after it was recorded", e.seq, e.kind);
    }
    assert_eq!(events[1].0.payload["worker_id"], "test-worker");
    let all = serde_json::to_string(&events.iter().map(|(e, _)| e).collect::<Vec<_>>()).unwrap();
    assert!(!all.contains("ghp_abc") && !all.contains("supersecretvalue99"), "{all}");

    // Replay after the fact returns the same history and ends immediately.
    let replay = h.sse_collect(id, Duration::from_secs(3)).await;
    assert_eq!(replay.len(), events.len());

    // The worker picks up the next run too; `group/other` is not a real git repo, so it
    // falls back to running in place and says so.
    let id2 = h.create("second", "group/other").await;
    h.wait_status(id2, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let ws2 = sidefleet_server::db::events_since(&h.env.pool, id2, 0).await.unwrap().into_iter().find(|e| e.kind == "workspace").unwrap().payload;
    assert_eq!(ws2["mode"], "checkout");
    assert!(ws2["note"].as_str().unwrap().contains("could not create a worktree"), "{ws2}");

    h.teardown().await;
}

#[tokio::test]
async fn stop_while_running_kills_the_agent_and_marks_stopped() {
    let h = Harness::start(1).await;
    let id = h.create("a slow task", "demo").await;
    h.wait_status(id, RunStatus::Running, Duration::from_secs(10)).await;

    // Let it get past its tool call, then stop it.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let pid = loop {
        let evs = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap();
        if evs.iter().any(|e| e.kind == "tool_result") {
            break evs.iter().find(|e| e.kind == "started").unwrap().payload["pid"].as_i64().unwrap() as i32;
        }
        assert!(tokio::time::Instant::now() < deadline, "agent never produced a tool result");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(sidefleet_worker::agent::process_group_alive(pid));

    let t0 = std::time::Instant::now();
    let r = h.http.post(format!("{}/v1/runs/{id}/stop", h.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let run = h.wait_status(id, RunStatus::Stopped, Duration::from_secs(10)).await;
    assert!(t0.elapsed() < Duration::from_secs(6), "stop took {:?}", t0.elapsed());
    assert_eq!(run.result.unwrap()["reason"], "stopped by request");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!sidefleet_worker::agent::process_group_alive(pid), "agent process group survived the stop");

    let kinds: Vec<String> = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap().into_iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&"stop_requested".to_string()), "{kinds:?}");
    assert!(kinds.contains(&"stopped".to_string()), "{kinds:?}");
    assert_eq!(kinds.last().unwrap(), "status");
    assert!(!kinds.contains(&"result".to_string()), "no final result after a kill: {kinds:?}");

    h.teardown().await;
}

#[tokio::test]
async fn gzipped_output_gets_past_a_firewall_that_reads_the_raw_body() {
    let h = Harness::start_behind_firewall(1, Firewall::RawBody).await;
    let id = h.create("bait the firewall", "demo").await;

    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let evs = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap();
    assert!(evs.iter().any(|e| e.payload["text"].as_str().is_some_and(|t| t.contains(FIREWALL_BAIT))), "the agent's words arrived as written");
    assert!(!evs.iter().any(|e| e.kind == "omitted"), "nothing was left out");

    h.teardown().await;
}

#[tokio::test]
async fn output_a_firewall_refuses_is_left_out_and_the_run_still_finishes() {
    let h = Harness::start_behind_firewall(1, Firewall::Unzipped).await;
    let id = h.create("bait the firewall", "demo").await;

    // Before, the worker resent the refused post forever: the run never finished.
    let run = h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    assert_eq!(run.result.unwrap()["subtype"], "success");

    let evs = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap();
    assert!(!evs.iter().any(|e| e.payload.to_string().contains(FIREWALL_BAIT)), "the refused text never got through");
    let note = evs.iter().find(|e| e.kind == "omitted").expect("the page says something is missing");
    assert!(note.payload["message"].as_str().unwrap().contains("the server refused it (403 Forbidden)"), "{}", note.payload);
    assert_eq!(note.payload["status"], 403);
    // Only the refused event is missing: what came with it and after it arrived.
    for kind in ["tool_result", "result", "snapshot"] {
        assert!(evs.iter().any(|e| e.kind == kind), "{kind} missing: {:?}", evs.iter().map(|e| &e.kind).collect::<Vec<_>>());
    }
    assert!(evs.iter().any(|e| e.payload["text"] == "The working tree has one untracked file."));

    h.teardown().await;
}

#[tokio::test]
async fn stop_while_git_hangs_after_the_agent_finishes_reports_the_run() {
    let h = Harness::start(1).await;
    let id = h.create("jam the snapshot", "demo").await;

    // The agent finishes, then snapshotting its changes hangs in git.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap().iter().any(|e| e.kind == "result") {
        assert!(tokio::time::Instant::now() < deadline, "agent never finished");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.dev_get::<Run>(&format!("/v1/runs/{id}")).await.status, RunStatus::Running);

    let t0 = std::time::Instant::now();
    let r = h.http.post(format!("{}/v1/runs/{id}/stop", h.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let run = h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(10)).await;
    assert!(t0.elapsed() < Duration::from_secs(5), "stop took {:?}", t0.elapsed());
    assert_eq!(run.result.unwrap()["subtype"], "success", "the agent's own outcome is kept");

    let evs = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap();
    assert!(!evs.iter().any(|e| e.kind == "diff"), "no diff from an abandoned snapshot");
    let note = evs.iter().find(|e| e.kind == "error").expect("the page is told why there is no diff");
    assert_eq!(note.payload["message"], "This turn's changes were not recorded: the run was stopped.");

    h.teardown().await;
}

#[tokio::test]
async fn parallel_tasks_on_one_repo_run_side_by_side_in_separate_worktrees() {
    let h = Harness::start(2).await;
    let a = h.create("slow one", "demo").await;
    let b = h.create("slow two", "demo").await;
    // Both must be running at the same time (parallel = 2), in different worktrees.
    let ra = h.wait_status(a, RunStatus::Running, Duration::from_secs(10)).await;
    let rb = h.wait_status(b, RunStatus::Running, Duration::from_secs(10)).await;
    assert_eq!(ra.status, RunStatus::Running);
    assert_eq!(rb.status, RunStatus::Running);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let (wa, wb) = loop {
        let ea = sidefleet_server::db::events_since(&h.env.pool, a, 0).await.unwrap();
        let eb = sidefleet_server::db::events_since(&h.env.pool, b, 0).await.unwrap();
        let fa = ea.iter().find(|e| e.kind == "workspace").map(|e| e.payload.clone());
        let fb = eb.iter().find(|e| e.kind == "workspace").map(|e| e.payload.clone());
        if let (Some(x), Some(y)) = (fa, fb) { break (x, y); }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(wa["mode"], "worktree");
    assert_eq!(wb["mode"], "worktree");
    assert_ne!(wa["path"], wb["path"], "each task has its own worktree");
    assert_ne!(wa["branch"], wb["branch"]);
    // Stop both so the test ends quickly.
    for id in [a, b] {
        h.http.post(format!("{}/v1/runs/{id}/stop", h.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    }
    h.wait_status(a, RunStatus::Stopped, Duration::from_secs(10)).await;
    h.wait_status(b, RunStatus::Stopped, Duration::from_secs(10)).await;
    h.teardown().await;
}

#[tokio::test]
async fn in_place_tasks_on_the_same_repo_run_one_at_a_time() {
    let h = Harness::start(2).await;
    let mk = |task: &'static str| {
        let http = h.http.clone(); let base = h.env.base_url.clone();
        async move {
            let r = http.post(format!("{base}/v1/runs")).bearer_auth(DEV_KEY)
                .json(&json!({"task": task, "model": "claude-haiku-5-5", "repo": "demo", "isolation": "checkout"}))
                .send().await.unwrap();
            assert_eq!(r.status(), 202);
            r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse::<Uuid>().unwrap()
        }
    };
    let a = mk("slow first").await;
    let b = mk("second").await;
    h.wait_status(a, RunStatus::Running, Duration::from_secs(10)).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let rb: Run = h.dev_get(&format!("/v1/runs/{b}")).await;
    assert_eq!(rb.status, RunStatus::Queued, "second in-place task must wait for the first on the same repo");
    h.http.post(format!("{}/v1/runs/{a}/stop", h.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    h.wait_status(a, RunStatus::Stopped, Duration::from_secs(10)).await;
    h.wait_status(b, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let ws = sidefleet_server::db::events_since(&h.env.pool, b, 0).await.unwrap().into_iter().find(|e| e.kind == "workspace").unwrap().payload;
    assert_eq!(ws["mode"], "checkout");
    h.teardown().await;
}

#[tokio::test]
async fn tasks_go_to_machines_with_their_agent_and_codex_threads_resume() {
    let h = Harness::start(3).await;
    let ws: Vec<serde_json::Value> = h.dev_get("/v1/workers").await;
    let codex = &ws[0]["capabilities"]["agents"]["codex"];
    assert_eq!(codex["signed_in"], true, "{codex}");
    assert_eq!(codex["models"], json!(["gpt-fake"]));
    assert!(ws[0]["capabilities"]["agents"].get("opencode").is_none());

    // No opencode on this machine: its task waits for a machine that has it.
    let oc = h.create_with("for opencode", "demo", "opencode", "openrouter/moonshotai/kimi-k2").await;
    let id = h.create_with("fix the build", "demo", "codex", "gpt-fake").await;
    let run = h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(10)).await;
    assert_eq!(run.agent, sidefleet_core::Agent::Codex);
    assert_eq!(run.session_id.as_deref(), Some("fake-thread"));
    assert_eq!(run.result.as_ref().unwrap()["result"], "task=fix the build");
    let events = h.sse_collect(id, Duration::from_secs(3)).await;
    let init = events.iter().find(|(e, _)| e.kind == "agent_init").expect("agent_init").0.clone();
    assert_eq!(init.payload["agent"], "codex");
    let started = events.iter().find(|(e, _)| e.kind == "started").unwrap().0.clone();
    assert!(started.payload["command"].as_str().unwrap().contains("exec --json"), "{}", started.payload);

    // A reply resumes the Codex thread.
    let r = h
        .http
        .post(format!("{}/v1/runs/{id}/messages", h.env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": "now add a test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    let follow: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let run = h.wait_status(follow, RunStatus::Succeeded, Duration::from_secs(10)).await;
    assert_eq!(run.agent, sidefleet_core::Agent::Codex);
    assert_eq!(run.resume_session_id.as_deref(), Some("fake-thread"));
    assert_eq!(run.result.as_ref().unwrap()["result"], "task=now add a test");

    assert_eq!(h.wait_status(oc, RunStatus::Queued, Duration::from_secs(1)).await.status, RunStatus::Queued);
    h.teardown().await;
}

#[tokio::test]
async fn each_turn_reports_its_changes_and_the_thread_total() {
    let h = Harness::start(2).await;
    let id = h.create("edit the readme", "demo").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).filter(|k| *k != "stderr").collect();
    // The snapshots and the diff land before the run's final status.
    assert_eq!(&kinds[kinds.len() - 4..], ["result", "snapshot", "diff", "status"], "{kinds:?}");
    let d = &events.iter().find(|e| e.kind == "diff").unwrap().payload;
    let files: Vec<(&str, &str)> = d["turn"]["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap(), f["status"].as_str().unwrap())).collect();
    assert_eq!(files, vec![("README.md", "modified"), ("notes.txt", "added")]);
    assert_eq!(d["turn"]["additions"], 3);
    assert_eq!(d["turn"]["deletions"], 0);
    assert!(d["turn"]["files"][0]["patch"].as_str().unwrap().contains("+edited by the agent"));
    assert!(d["total"].is_null(), "the first turn is the total");

    // A follow-up reports only its own change, and the thread's total so far.
    let r = h.http.post(format!("{}/v1/runs/{id}/messages", h.env.base_url)).bearer_auth(DEV_KEY).json(&json!({"task": "rename the notes"})).send().await.unwrap();
    let follow: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    h.wait_status(follow, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = sidefleet_server::db::events_since(&h.env.pool, follow, 0).await.unwrap();
    let d = &events.iter().find(|e| e.kind == "diff").unwrap().payload;
    let turn: Vec<(&str, &str)> = d["turn"]["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap(), f["status"].as_str().unwrap())).collect();
    assert_eq!(turn, vec![("docs-notes.txt", "renamed")]);
    assert_eq!(d["turn"]["files"][0]["old_path"], "notes.txt");
    let total: Vec<&str> = d["total"]["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(total, vec!["README.md", "docs-notes.txt"]);
    h.teardown().await;
}

fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn machine(env: &TestEnv, id: &str, root: &std::path::Path, heartbeat: Duration) -> WorkerConfig {
    WorkerConfig {
        control_url: env.base_url.clone(),
        token: WORKER_TOKEN.into(),
        worker_id: id.into(),
        display_name: id.into(),
        repos_root: root.to_path_buf(),
        claude_bin: fake_bin(),
        codex_bin: "/nonexistent/codex".into(),
        opencode_bin: "/nonexistent/opencode".into(),
        antigravity_bin: "/nonexistent/agy".into(),
        permission_mode: "acceptEdits".into(),
        max_turns: None,
        extra_args: vec![],
        poll_interval: Duration::from_millis(200),
        heartbeat_interval: heartbeat,
        check_sign_in: false,
        scan_depth: 2,
        max_runs: None,
        parallel: 1,
        worktrees_dir: root.join(".worktrees"),
        version: "test-build".into(),
        allow_remote_update: false,
        approval_exe: None,
        approval_timeout: Duration::from_secs(20),
        env_file: None,
    }
}

/// A repo's setup runs before the agent, once per worktree, and Clean up on the page
/// removes the finished worktree and reports back.
#[tokio::test]
async fn a_new_worktree_is_set_up_and_clean_up_removes_it_when_finished() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let root = tempfile::tempdir().unwrap();
    let (origin, demo) = (root.path().join("origin.git"), root.path().join("demo"));
    git_out(root.path(), &["init", "-q", "--bare", origin.to_str().unwrap()]);
    std::fs::create_dir_all(&demo).unwrap();
    git_init(&demo);
    git_out(&demo, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git_out(&demo, &["push", "-q", "origin", "main"]);
    git_out(&demo, &["remote", "set-head", "origin", "main"]);
    std::fs::write(demo.join(".git/info/exclude"), ".env\nready.txt\n").unwrap();
    std::fs::write(demo.join(".env"), "SECRET=1\n").unwrap();
    std::fs::create_dir_all(demo.join(".sidefleet")).unwrap();
    std::fs::write(demo.join(".sidefleet/worktree.json"), r#"{"copy": [".env"], "setup": "cat .env > ready.txt"}"#).unwrap();

    let worker = tokio::spawn(run_worker(machine(&env, "box", root.path(), Duration::from_millis(200))));
    let create = |http: Client, url: String| async move {
        for _ in 0..100 {
            let r = http.post(format!("{url}/v1/runs")).bearer_auth(DEV_KEY).json(&json!({"task": "hello", "model": "claude-haiku-5-5", "repo": "demo"})).send().await.unwrap();
            if r.status() == 202 {
                return r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse::<Uuid>().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the machine never came up");
    };
    let id = create(http.clone(), env.base_url.clone()).await;
    let mut done = false;
    for _ in 0..150 {
        let run: Run = http.get(format!("{}/v1/runs/{id}", env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if run.status.is_terminal() {
            assert_eq!(run.status, RunStatus::Succeeded);
            done = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(done, "the task never finished");

    let events = sidefleet_server::db::events_since(&env.pool, id, 0).await.unwrap();
    let path = events.iter().find(|e| e.kind == "workspace").unwrap().payload["path"].as_str().unwrap().to_string();
    let path = std::path::Path::new(&path);
    assert_eq!(std::fs::read_to_string(path.join("ready.txt")).unwrap(), "SECRET=1\n", "the command ran after the copy");
    let setup = events.iter().find(|e| e.kind == "worktree_setup" && e.payload["state"] == "done").unwrap();
    assert_eq!(setup.payload["copied"], json!([".env"]));
    let started = events.iter().position(|e| e.kind == "started").unwrap();
    assert!(events.iter().position(|e| e.kind == "worktree_setup" && e.payload["state"] == "done").unwrap() < started, "before the agent");

    let url = format!("{}/v1/workers/box/clean-worktrees", env.base_url);
    let r = http.post(&url).bearer_auth(DEV_KEY).json(&json!({"mode": "preview"})).send().await.unwrap();
    assert_eq!(r.status(), 202);
    let mut preview = serde_json::Value::Null;
    for _ in 0..100 {
        let s: serde_json::Value = http.get(&url).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if !s["preview"].is_null() {
            preview = s["preview"].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(preview["items"][0]["state"], "on_default", "{preview}");
    assert_eq!(preview["items"][0]["task"], "hello", "named by its task: {preview}");
    assert!(path.exists(), "a preview deletes nothing");

    let r = http.post(&url).bearer_auth(DEV_KEY).json(&json!({"mode": "remove", "ids": [id]})).send().await.unwrap();
    assert_eq!(r.status(), 202);
    let mut report = serde_json::Value::Null;
    for _ in 0..100 {
        let s: serde_json::Value = http.get(&url).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if s["pending"].is_null() && !s["cleanup"].is_null() {
            report = s["cleanup"].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(report["removed"], 1, "{report}");
    assert!(!path.exists());
    worker.abort();
    env.teardown().await;
}

#[tokio::test]
async fn a_failover_run_pushes_checkpoints_and_continues_on_another_machine_when_its_machine_drops() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let tmp = tempfile::tempdir().unwrap();
    // One project on a shared remote, cloned on two machines.
    let seed = tmp.path().join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git_init(&seed);
    let origin = tmp.path().join("origin.git");
    git_out(tmp.path(), &["clone", "-q", "--bare", seed.to_str().unwrap(), origin.to_str().unwrap()]);
    let (laptop, desktop) = (tmp.path().join("laptop"), tmp.path().join("desktop"));
    for m in [&laptop, &desktop] {
        std::fs::create_dir_all(m).unwrap();
        git_out(m, &["clone", "-q", origin.to_str().unwrap(), "demo"]);
    }

    // The laptop takes the task; its heartbeat is long so the test decides when it "drops".
    let a = tokio::spawn(run_worker(machine(&env, "laptop", &laptop, Duration::from_secs(3600))));
    // A run without failover changes files too but never pushes (checked on origin below).
    let r = http
        .post(format!("{}/v1/runs", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": "write", "model": "claude-haiku-5-5", "repo": "demo"}))
        .send()
        .await
        .unwrap();
    let plain: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    for _ in 0..100 {
        let run: Run = http.get(format!("{}/v1/runs/{plain}", env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if run.status.is_terminal() {
            assert_eq!(run.status, RunStatus::Succeeded);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM run_events WHERE run_id = $1 AND kind = 'checkpoint'").bind(plain).fetch_one(&env.pool).await.unwrap();
    assert_eq!(n, 0);
    let r = http
        .post(format!("{}/v1/runs", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": "write slow", "model": "claude-haiku-5-5", "repo": "demo", "failover": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    let id: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();

    // After the Bash call that wrote a file, the worker pushes a checkpoint of the task branch.
    let branch = format!("sidefleet/{}", &id.simple().to_string()[..8]);
    let mut checkpoint = None;
    for _ in 0..100 {
        let row: Option<(serde_json::Value,)> =
            sqlx::query_as("SELECT payload FROM run_events WHERE run_id = $1 AND kind = 'checkpoint'").bind(id).fetch_optional(&env.pool).await.unwrap();
        if let Some((p,)) = row {
            checkpoint = Some(p);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let checkpoint = checkpoint.expect("a checkpoint event");
    assert_eq!(checkpoint["branch"], branch.as_str(), "{checkpoint}");
    let sha = checkpoint["sha"].as_str().unwrap().to_string();
    assert_eq!(git_out(&origin, &["rev-parse", &format!("refs/heads/{branch}")]), sha);
    assert_eq!(git_out(&origin, &["show", &format!("{sha}:failover.txt")]), "half done");
    // Nothing but the task branch was pushed.
    assert_eq!(git_out(&origin, &["for-each-ref", "--format=%(refname)", "refs/heads"]), format!("refs/heads/main\nrefs/heads/{branch}"));

    // The laptop drops: its worker stops and it misses heartbeats; the reaper moves the run.
    a.abort();
    sqlx::query("UPDATE workers SET last_heartbeat_at = now() - interval '2 minutes' WHERE id = 'laptop'").execute(&env.pool).await.unwrap();
    sidefleet_server::db::reap_orphaned_runs(&env.pool, 90).await.unwrap();
    let thread: Vec<Run> = http
        .get(format!("{}/v1/runs/{id}/thread", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(thread.len(), 2);
    assert_eq!(thread[0].status, RunStatus::Failed);
    let moved = thread[1].clone();
    assert_eq!(moved.resume_from_branch.as_deref(), Some(branch.as_str()));

    // The desktop picks it up and starts from the pushed branch.
    let b = tokio::spawn(run_worker(machine(&env, "desktop", &desktop, Duration::from_secs(15))));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let run = loop {
        let run: Run = http.get(format!("{}/v1/runs/{}", env.base_url, moved.id)).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if run.status.is_terminal() {
            break run;
        }
        assert!(tokio::time::Instant::now() < deadline, "moved run is still {:?}", run.status);
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.worker_id.as_deref(), Some("desktop"));
    let (ws,): (serde_json::Value,) = sqlx::query_as("SELECT payload FROM run_events WHERE run_id = $1 AND kind = 'workspace'")
        .bind(moved.id)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(ws["resumed_from"], branch.as_str(), "{ws}");
    let wt = std::path::PathBuf::from(ws["path"].as_str().unwrap());
    assert!(wt.starts_with(&desktop));
    assert_eq!(std::fs::read_to_string(wt.join("failover.txt")).unwrap(), "half done\n");
    git_out(&wt, &["merge-base", "--is-ancestor", &sha, "HEAD"]);

    b.abort();
    env.teardown().await;
}

#[tokio::test]
async fn each_run_is_snapshotted_and_a_thread_can_be_restored_to_before_a_message() {
    let h = Harness::start(3).await;
    let id = h.create("edit the readme", "demo").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap();
    let wt = std::path::PathBuf::from(events.iter().find(|e| e.kind == "workspace").unwrap().payload["path"].as_str().unwrap().to_string());
    let snap = events.iter().find(|e| e.kind == "snapshot").expect("snapshot event").payload.clone();
    assert!(wt.join("notes.txt").exists());
    // The snapshots live under hidden refs in the repo, not on any branch.
    let repo = h._repos.path().join("demo");
    let refs = std::process::Command::new("git").arg("-C").arg(&repo).args(["for-each-ref", "--format=%(refname) %(objectname)", "refs/sidefleet/"]).output().unwrap();
    let refs = String::from_utf8_lossy(&refs.stdout);
    assert!(refs.contains(&format!("refs/sidefleet/snapshots/{id}/{id}/before {}", snap["before"].as_str().unwrap())), "{refs}");
    assert!(refs.contains(&format!("refs/sidefleet/snapshots/{id}/{id}/after {}", snap["after"].as_str().unwrap())), "{refs}");

    // Restore to before that message: its files are back as they were, and the restore shows what it undid.
    let r = h.http.post(format!("{}/v1/runs/{id}/restore", h.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    assert_eq!(r.status(), 202);
    let rid: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let restore = h.wait_status(rid, RunStatus::Succeeded, Duration::from_secs(15)).await;
    assert_eq!(restore.kind, "restore");
    assert_eq!(restore.parent_id, Some(id));
    assert!(!wt.join("notes.txt").exists(), "the agent's new file is gone");
    assert_eq!(std::fs::read_to_string(wt.join("README.md")).unwrap(), "demo\n");
    let revents = sidefleet_server::db::events_since(&h.env.pool, rid, 0).await.unwrap();
    let kinds: Vec<&str> = revents.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, vec!["status", "status", "workspace", "snapshot", "diff", "restored", "status"], "{kinds:?}");
    let undone: Vec<(&str, &str)> = revents[4].payload["turn"]["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap(), f["status"].as_str().unwrap())).collect();
    assert_eq!(undone, vec![("README.md", "modified"), ("notes.txt", "deleted")]);

    // The conversation continues on the same session after a restore.
    let r = h.http.post(format!("{}/v1/runs/{id}/messages", h.env.base_url)).bearer_auth(DEV_KEY).json(&json!({"task": "go on"})).send().await.unwrap();
    assert_eq!(r.status(), 202);
    let fid: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let f = h.wait_status(fid, RunStatus::Succeeded, Duration::from_secs(15)).await;
    assert_eq!(f.resume_session_id.as_deref(), Some("fake-session"));
    h.teardown().await;
}

#[tokio::test]
async fn a_thread_forks_into_a_new_thread_with_another_agent_and_the_files_so_far() {
    let h = Harness::start(2).await;
    let id = h.create("edit the readme", "demo").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let src_ws = sidefleet_server::db::events_since(&h.env.pool, id, 0).await.unwrap().into_iter().find(|e| e.kind == "workspace").unwrap().payload;

    // Fork into Codex with a chosen model.
    let r = h
        .http
        .post(format!("{}/v1/runs/{id}/fork", h.env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": "now review it", "agent": "codex", "model": "gpt-fake"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    let fid: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    let fork = h.wait_status(fid, RunStatus::Succeeded, Duration::from_secs(15)).await;
    assert_eq!(fork.parent_id, None, "a fork is a thread of its own");
    assert_eq!(fork.forked_from, Some(id));
    assert_eq!(fork.agent, sidefleet_core::Agent::Codex);
    assert_eq!(fork.model, "gpt-fake");
    assert_eq!(fork.pinned_worker_id.as_deref(), Some("test-worker"), "runs where the files are");

    // Codex got the earlier conversation ahead of the new message.
    let said = fork.result.as_ref().unwrap()["result"].as_str().unwrap().to_string();
    assert!(said.starts_with("task=This task continues a conversation"), "{said}");
    assert!(said.contains("## User\nedit the readme") && said.contains("The working tree has one untracked file."), "{said}");
    assert!(said.ends_with("New message:\n\nnow review it"), "{said}");

    // Its own worktree and branch, starting with the source's files; nothing for its own diff to show.
    let events = sidefleet_server::db::events_since(&h.env.pool, fid, 0).await.unwrap();
    let ws = events.iter().find(|e| e.kind == "workspace").unwrap().payload.clone();
    assert_eq!(ws["mode"], "worktree");
    assert_ne!(ws["path"], src_ws["path"]);
    assert_ne!(ws["branch"], src_ws["branch"]);
    let wt = std::path::PathBuf::from(ws["path"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(wt.join("notes.txt")).unwrap(), "one\ntwo\n");
    assert!(std::fs::read_to_string(wt.join("README.md")).unwrap().contains("edited by the agent"));
    assert!(events.iter().any(|e| e.kind == "snapshot"));
    assert!(!events.iter().any(|e| e.kind == "diff"), "the fork changed nothing itself");
    h.teardown().await;
}

async fn create_ask(h: &Harness, task: &str) -> Uuid {
    let r = h
        .http
        .post(format!("{}/v1/runs", h.env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": task, "model": "claude-haiku-5-5", "repo": "demo", "permission_mode": "ask"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap()
}

async fn pending_approval(h: &Harness, id: Uuid) -> serde_json::Value {
    for _ in 0..100 {
        let list: Vec<serde_json::Value> = h.dev_get(&format!("/v1/runs/{id}/approvals")).await;
        if let Some(a) = list.iter().find(|a| a["status"] == "pending") {
            return a.clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no approval was requested for {id}");
}

async fn decide(h: &Harness, id: Uuid, approval: &serde_json::Value, verb: &str) {
    let aid = approval["id"].as_str().unwrap();
    let r = h.http.post(format!("{}/v1/runs/{id}/approvals/{aid}/{verb}", h.env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
}

/// "Ask me": the agent's permission prompt reaches the page, waits, and the agent goes on
/// once someone approves; a denial reaches the agent as an error tool result.
#[tokio::test]
async fn ask_me_waits_for_approval_on_the_page() {
    let h = Harness::start(2).await;

    let id = create_ask(&h, "ask before cleaning up").await;
    let a = pending_approval(&h, id).await;
    assert_eq!(a["tool_name"], "Bash");
    assert_eq!(a["input"]["command"], "rm -rf build");
    assert_eq!(a["tool_use_id"], "tu_ask");
    // The agent waits: the run is still going, with no result yet.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.dev_get::<Run>(&format!("/v1/runs/{id}")).await.status, RunStatus::Running);
    decide(&h, id, &a, "approve").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = h.sse_collect(id, Duration::from_secs(5)).await;
    let result = events.iter().find(|(e, _)| e.kind == "tool_result" && e.payload["tool_use_id"] == "tu_ask").expect("tool result");
    assert_eq!(result.0.payload["content"], "approved and ran");
    let started = events.iter().find(|(e, _)| e.kind == "started").unwrap();
    let command = started.0.payload["command"].as_str().unwrap();
    assert!(command.contains("--permission-mode acceptEdits") && command.contains("--permission-prompt-tool mcp__sidefleet__approve"), "{command}");

    let id = create_ask(&h, "ask before cleaning up again").await;
    let a = pending_approval(&h, id).await;
    decide(&h, id, &a, "deny").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = h.sse_collect(id, Duration::from_secs(5)).await;
    let result = events.iter().find(|(e, _)| e.kind == "tool_result" && e.payload["tool_use_id"] == "tu_ask").expect("tool result");
    assert_eq!(result.0.payload["is_error"], true);
    assert!(result.0.payload["content"].as_str().unwrap().contains("denied"), "{}", result.0.payload);

    h.teardown().await;
}

/// The org's policies at the tool-call boundary: the worker asks the control plane about
/// each call its hook passes on. An allowed call runs, a denied one never does, and one a
/// policy holds waits until someone approves it on the Approvals page.
async fn set_mode(h: &Harness, mode: &str) {
    let r = h.http.put(format!("{}/v1/control/mode", h.env.base_url)).bearer_auth(DEV_KEY).json(&json!({"mode": mode})).send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
}

/// A tool call's result in the run's events, by its id.
fn result_of(events: &[(RunEvent, std::time::Instant)], tu: &str) -> serde_json::Value {
    events.iter().find(|(e, _)| e.kind == "tool_result" && e.payload["tool_use_id"] == tu).unwrap_or_else(|| panic!("{tu}")).0.payload.clone()
}

/// An org that never turned the control plane on runs exactly as before: no hook, nothing checked.
#[tokio::test]
async fn with_the_control_plane_off_runs_get_no_policy_hook() {
    let h = Harness::start(1).await;
    let id = h.create("policy check", "demo").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = h.sse_collect(id, Duration::from_secs(5)).await;
    let started = events.iter().find(|(e, _)| e.kind == "started").unwrap();
    assert!(!started.0.payload["command"].as_str().unwrap().contains("policy-hook"), "{}", started.0.payload);
    // The fake agent finds no hook to ask, so it reports the calls as unchecked runs.
    assert_eq!(result_of(&events, "tu_p2")["content"], "ran (no hook)");
    let act: serde_json::Value = h.dev_get("/v1/activity?type=tool_call").await;
    assert_eq!(act["events"], json!([]));
    h.teardown().await;
}

/// Watch only: every call is checked and recorded, none is held or blocked.
#[tokio::test]
async fn in_watch_mode_every_call_runs_and_is_noted() {
    let h = Harness::start(1).await;
    set_mode(&h, "watch").await;
    let id = h.create("policy check", "demo").await;
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;
    let events = h.sse_collect(id, Duration::from_secs(5)).await;
    for tu in ["tu_p1", "tu_p2", "tu_p3"] {
        assert_eq!(result_of(&events, tu)["content"], "ran (defer)", "{tu}");
    }
    let started = events.iter().find(|(e, _)| e.kind == "started").unwrap();
    assert!(started.0.payload["command"].as_str().unwrap().contains("--watch"), "{}", started.0.payload);
    assert!(events.iter().any(|(e, _)| e.kind == "policy_noted" && e.payload["would"] == "deny"));
    let ins: serde_json::Value = h.dev_get("/v1/control/insight").await;
    assert_eq!(ins["would_deny"], 1);
    assert_eq!(ins["would_need_approval"], 1);
    h.teardown().await;
}

#[tokio::test]
async fn policies_decide_each_tool_call_before_it_runs() {
    let h = Harness::start(1).await;
    set_mode(&h, "balanced").await;
    let id = h.create("policy check", "demo").await;
    let mut held = None;
    for _ in 0..100 {
        let v: serde_json::Value = h.dev_get("/v1/approvals?status=pending").await;
        if let Some(a) = v["approvals"].as_array().and_then(|l| l.first()).cloned() {
            held = Some(a);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let held = held.expect("the psql call was held for approval");
    assert_eq!(held["kind"], "policy");
    assert_eq!(held["policy"]["name"], "Production data access");
    assert_eq!(held["runtime"], "Claude Code on Test Worker");
    // Nothing runs while it waits.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.dev_get::<Run>(&format!("/v1/runs/{id}")).await.status, RunStatus::Running);
    let r = h.http.post(format!("{}/v1/approvals/{}/approve", h.env.base_url, held["id"].as_str().unwrap())).bearer_auth(DEV_KEY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    h.wait_status(id, RunStatus::Succeeded, Duration::from_secs(15)).await;

    let events = h.sse_collect(id, Duration::from_secs(5)).await;
    let result = |tu: &str| events.iter().find(|(e, _)| e.kind == "tool_result" && e.payload["tool_use_id"] == tu).unwrap_or_else(|| panic!("{tu}")).0.payload.clone();
    assert_eq!(result("tu_p1")["content"], "ran (defer)", "allowed: Claude Code's own mode decides");
    assert_eq!(result("tu_p2")["is_error"], true);
    assert!(result("tu_p2")["content"].as_str().unwrap().contains("open a pull request instead"), "{}", result("tu_p2"));
    assert!(events.iter().any(|(e, _)| e.kind == "policy_denied" && e.payload["policy"]["name"] == "Push to protected branches"));
    assert_eq!(result("tu_p3")["content"], "ran (allow)", "approved for exactly this call");
    let started = events.iter().find(|(e, _)| e.kind == "started").unwrap();
    assert!(started.0.payload["command"].as_str().unwrap().contains("policy-hook --socket"), "{}", started.0.payload);

    let act: serde_json::Value = h.dev_get("/v1/activity").await;
    let outcomes: Vec<&str> = act["events"].as_array().unwrap().iter().map(|e| e["outcome"].as_str().unwrap()).collect();
    for want in ["started", "allowed", "denied", "approval_required", "approved", "succeeded"] {
        assert!(outcomes.contains(&want), "{want} in {outcomes:?}");
    }
    h.teardown().await;
}

#[tokio::test]
async fn an_idle_worker_starts_a_new_task_at_once() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("demo")).unwrap();
    git_init(&tmp.path().join("demo"));
    // The default poll interval: without a held claim a task would wait up to 2s for the next poll.
    let cfg = WorkerConfig { poll_interval: Duration::from_secs(2), ..machine(&env, "w", tmp.path(), Duration::from_secs(15)) };
    let worker = tokio::spawn(run_worker(cfg));
    for _ in 0..50 {
        let ws: Vec<serde_json::Value> = http.get(format!("{}/v1/workers", env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if !ws.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Idle past a poll interval, so the worker is between polls (or holding a claim).
    tokio::time::sleep(Duration::from_millis(2500)).await;

    let asked = tokio::time::Instant::now();
    let r = http
        .post(format!("{}/v1/runs", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": "say hi", "model": "claude-haiku-5-5", "repo": "demo"}))
        .send()
        .await
        .unwrap();
    let id: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"].as_str().unwrap().parse().unwrap();
    loop {
        let run: Run = http.get(format!("{}/v1/runs/{id}", env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
        if run.status != RunStatus::Queued {
            break;
        }
        assert!(asked.elapsed() < Duration::from_secs(1), "still queued after {:?}", asked.elapsed());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    worker.abort();
    env.teardown().await;
}

// ---- an agent whose sign-in expired ----

/// A fake Claude Code that is signed in while `<dir>/signed-in` exists. Signed out, every task
/// fails at once as an expired sign-in does. `auth status` says which; `auth login` prints a
/// link, asks for a code and signs in when it's `right-code`.
fn signed_out_claude(dir: &std::path::Path) -> String {
    let marker = dir.join("signed-in");
    let script = format!(
        r#"#!/bin/sh
M='{marker}'
if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fake)"; exit 0; fi
if [ "$1 $2" = "auth status" ]; then
  if [ -f "$M" ]; then echo '{{"loggedIn": true}}'; else echo '{{"loggedIn": false}}'; fi
  exit 0
fi
if [ "$1 $2" = "auth login" ]; then
  echo "Opening browser to sign in..."
  echo "If the browser didn't open, visit: https://example.com/oauth/authorize?client=fake&state=xyz"
  printf 'Paste code here if prompted > '
  read code
  if [ "$code" = "right-code" ]; then touch "$M"; echo "Login successful."; exit 0; fi
  echo "Invalid code."; exit 1
fi
if [ -f "$M" ]; then exec '{real}' "$@"; fi
case " $* " in
  *" --output-format json "*)
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: OAuth session expired and could not be refreshed"}}'
    exit 1;;
esac
printf '%s\n' '{{"type":"system","subtype":"init","model":"m","session_id":"s","tools":[],"cwd":"/"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: OAuth session expired and could not be refreshed","session_id":"s"}}'
exit 1
"#,
        marker = marker.display(),
        real = fake_bin()
    );
    let path = dir.join("claude");
    std::fs::write(&path, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().to_string()
}

async fn dev_json(http: &Client, env: &TestEnv, method: reqwest::Method, path: &str, body: Option<serde_json::Value>) -> serde_json::Value {
    let mut r = http.request(method, format!("{}{path}", env.base_url)).bearer_auth(DEV_KEY);
    if let Some(b) = body {
        r = r.json(&b);
    }
    let r = r.send().await.unwrap();
    let status = r.status();
    let v = r.json().await.unwrap_or(serde_json::Value::Null);
    assert!(status.is_success(), "{path}: {status} {v}");
    v
}

/// Wait until `check` holds for the JSON at `path`.
async fn wait_for(http: &Client, env: &TestEnv, path: &str, what: &str, check: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    for _ in 0..150 {
        let v = dev_json(http, env, reqwest::Method::GET, path, None).await;
        if check(&v) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A machine whose Claude Code is signed out, with one task that ran into it.
async fn signed_out_machine(dir: &std::path::Path, env: &TestEnv, http: &Client) -> (tokio::task::JoinHandle<anyhow::Result<()>>, Uuid) {
    std::fs::create_dir_all(dir.join("demo")).unwrap();
    git_init(&dir.join("demo"));
    std::fs::write(dir.join("signed-in"), "").unwrap();
    let cfg = WorkerConfig { claude_bin: signed_out_claude(dir), approval_exe: None, ..machine(env, "studio", dir, Duration::from_millis(500)) };
    let worker = tokio::spawn(run_worker(cfg));
    wait_for(http, env, "/v1/workers", "the machine", |v| v.as_array().is_some_and(|a| !a.is_empty())).await;
    // Look at the inbox once, so what comes next is new to us.
    dev_json(http, env, reqwest::Method::GET, "/v1/inbox", None).await;
    // Its sign-in expires.
    std::fs::remove_file(dir.join("signed-in")).unwrap();
    let r = dev_json(http, env, reqwest::Method::POST, "/v1/runs", Some(json!({"task": "say hi", "model": "claude-haiku-5-5", "repo": "demo"}))).await;
    let id: Uuid = r["id"].as_str().unwrap().parse().unwrap();
    (worker, id)
}

/// The task isn't failed: it goes back in the queue, the machine stops taking Claude Code
/// tasks, and the person is told what to run. A recheck that finds it signed in again
/// lets the task run.
#[tokio::test]
async fn an_expired_sign_in_requeues_the_task_and_a_recheck_resumes_it() {
    std::env::set_var("SIDEFLEET_SIGNIN_RECHECK_SECS", "1");
    let env = TestEnv::start().await;
    let http = Client::new();
    let dir = tempfile::tempdir().unwrap();
    let (worker, id) = signed_out_machine(dir.path(), &env, &http).await;

    let run = wait_for(&http, &env, &format!("/v1/runs/{id}"), "the run back in the queue", |r| {
        r["status"] == "queued" && r["worker_id"].is_null() && r["started_at"].is_null()
    })
    .await;
    assert_eq!(run["status"], "queued", "not failed");
    let workers = wait_for(&http, &env, "/v1/workers", "the signed-out mark", |v| v[0]["capabilities"]["signed_out"][0]["agent"] == "claude").await;
    assert!(workers[0]["capabilities"]["signed_out"][0]["message"].as_str().unwrap().contains("OAuth session expired"));
    let inbox = wait_for(&http, &env, "/v1/inbox", "the bell item", |v| v["items"].as_array().is_some_and(|i| !i.is_empty())).await;
    let item = &inbox["items"][0];
    assert_eq!(item["reason"], "signed_out");
    assert_eq!(item["detail"], "Claude Code on studio is signed out. Run `claude auth login` on studio, then it picks tasks up again.");
    assert_eq!(item["sign_in"]["worker_id"], "studio");
    // It stays queued: the machine takes no Claude Code tasks while signed out.
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(dev_json(&http, &env, reqwest::Method::GET, &format!("/v1/runs/{id}"), None).await["status"], "queued");

    // Signed in again on the machine: the next recheck clears the mark and the task runs.
    std::fs::write(dir.path().join("signed-in"), "").unwrap();
    wait_for(&http, &env, &format!("/v1/runs/{id}"), "the task to run", |r| r["status"] == "succeeded").await;
    let workers = dev_json(&http, &env, reqwest::Method::GET, "/v1/workers", None).await;
    assert!(workers[0]["capabilities"]["signed_out"].as_array().is_none_or(|a| a.is_empty()), "{}", workers[0]["capabilities"]["signed_out"]);
    worker.abort();
    env.teardown().await;
}

/// Stopping the requeued task doesn't lock its thread: once signed in again, the message that
/// waited behind it runs, and so does the next one.
#[tokio::test]
async fn a_thread_stopped_while_signed_out_carries_on_after_signing_in() {
    std::env::set_var("SIDEFLEET_SIGNIN_RECHECK_SECS", "1");
    let env = TestEnv::start().await;
    let http = Client::new();
    let dir = tempfile::tempdir().unwrap();
    let (worker, id) = signed_out_machine(dir.path(), &env, &http).await;
    wait_for(&http, &env, "/v1/workers", "the signed-out mark", |v| v[0]["capabilities"]["signed_out"][0]["agent"] == "claude").await;

    let messages = format!("/v1/runs/{id}/messages");
    let waiting = dev_json(&http, &env, reqwest::Method::POST, &messages, Some(json!({"task": "are you there?"}))).await;
    dev_json(&http, &env, reqwest::Method::POST, &format!("/v1/runs/{id}/stop"), None).await;
    std::fs::write(dir.path().join("signed-in"), "").unwrap();

    let path = format!("/v1/runs/{}", waiting["id"].as_str().unwrap());
    let run = wait_for(&http, &env, &path, "the waiting message to end", |r| r["status"] == "succeeded" || r["status"] == "failed").await;
    assert_eq!(run["status"], "succeeded", "{}", run["result"]);
    let next = dev_json(&http, &env, reqwest::Method::POST, &messages, Some(json!({"task": "and again"}))).await;
    let path = format!("/v1/runs/{}", next["id"].as_str().unwrap());
    wait_for(&http, &env, &path, "the next message to run", |r| r["status"] == "succeeded").await;
    worker.abort();
    env.teardown().await;
}

/// Sign in from the page: the worker runs the agent's own sign-in in a terminal, the page
/// gets the link and sends the code it asks for, and the queued task resumes.
#[tokio::test]
async fn signing_in_from_the_page_relays_the_link_and_the_code() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let dir = tempfile::tempdir().unwrap();
    let (worker, id) = signed_out_machine(dir.path(), &env, &http).await;
    wait_for(&http, &env, "/v1/workers", "the signed-out mark", |v| v[0]["capabilities"]["signed_out"][0]["agent"] == "claude").await;

    let started = dev_json(&http, &env, reqwest::Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude"}))).await;
    let sid = started["id"].as_str().unwrap().to_string();
    assert_eq!(started["manual"], "claude auth login");
    let s = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the code prompt", |v| v["state"] == "needs_code").await;
    assert_eq!(s["link"], "https://example.com/oauth/authorize?client=fake&state=xyz");
    // A wrong code would fail; the right one signs it in.
    dev_json(&http, &env, reqwest::Method::POST, &format!("/v1/sign-ins/{sid}/code"), Some(json!({"code": "right-code"}))).await;
    let done = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the sign-in to finish", |v| v["state"] == "done" || v["state"] == "failed").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["resumed"], 1);
    assert!(done["link"].is_null(), "the link is dropped once it's over");
    assert!(dir.path().join("signed-in").exists());
    wait_for(&http, &env, &format!("/v1/runs/{id}"), "the task to run", |r| r["status"] == "succeeded").await;
    worker.abort();
    env.teardown().await;
}

/// Signed out from the start: the machine says so in the bell before any task runs into it,
/// and the item can be dismissed.
#[tokio::test]
async fn an_agent_signed_out_at_start_up_shows_in_the_bell() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("demo")).unwrap();
    git_init(&dir.path().join("demo"));
    // Look at the inbox once first, so what comes next is new to us.
    dev_json(&http, &env, reqwest::Method::GET, "/v1/inbox", None).await;
    let cfg = WorkerConfig {
        claude_bin: signed_out_claude(dir.path()),
        check_sign_in: true,
        approval_exe: None,
        ..machine(&env, "studio", dir.path(), Duration::from_millis(500))
    };
    let worker = tokio::spawn(run_worker(cfg));
    let inbox = wait_for(&http, &env, "/v1/inbox", "the machine's bell item", |v| v["items"].as_array().is_some_and(|i| !i.is_empty())).await;
    let item = &inbox["items"][0];
    assert_eq!(item["kind"], "machine");
    assert_eq!(item["reason"], "signed_out");
    assert_eq!(item["title"], "Claude Code on studio is signed out");
    assert_eq!(item["sign_in"]["worker_id"], "studio");
    let id = item["id"].as_str().unwrap().to_string();
    dev_json(&http, &env, reqwest::Method::POST, &format!("/v1/inbox/{id}/dismiss"), None).await;
    let after = dev_json(&http, &env, reqwest::Method::GET, "/v1/inbox", None).await;
    assert_eq!(after["items"], json!([]), "dismissed");
    worker.abort();
    env.teardown().await;
}
