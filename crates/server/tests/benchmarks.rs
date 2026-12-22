//! Integration tests for model benchmarks (`/v1/runs/:id/replay`, `/v1/benchmarks`,
//! `/v1/benchmarks/:id`) and redacted JSONL export (`/v1/export/trajectories`).

use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};

async fn register_worker(http: &Client, base: &str, id: &str) {
    let r = http
        .post(format!("{base}/v1/worker/register"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "id": id,
            "display_name": format!("Machine {id}"),
            "capabilities": {
                "agents": {
                    "claude": { "version": "2.0.0", "signed_in": true },
                    "codex": { "version": "0.162.0", "signed_in": true },
                    "opencode": { "version": "1.19.0", "models": ["ollama/qwen3-coder:32b", "openrouter/deepseek/deepseek-v3"] }
                },
                "repos": [
                    {"name": "acme/app", "path": "/repos/app", "remote": "https://github.com/acme/app.git"}
                ]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

async fn claim_next(http: &Client, base: &str, worker: &str) -> Value {
    let r = http
        .post(format!("{base}/v1/worker/claim"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": worker,
            "repos": ["acme/app"],
            "agents": ["claude", "codex", "opencode"],
            "kinds": ["agent", "fork"]
        }))
        .send()
        .await
        .unwrap();
    if r.status() == StatusCode::NO_CONTENT {
        return Value::Null;
    }
    assert_eq!(r.status(), StatusCode::OK);
    r.json().await.unwrap()
}

async fn post_events(http: &Client, base: &str, worker: &str, run_id: &str, events: Value) {
    let r = http
        .post(format!("{base}/v1/worker/runs/{run_id}/events?worker_id={worker}"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({ "events": events }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

async fn finish_run(http: &Client, base: &str, worker: &str, run_id: &str, status: &str, result: Value) {
    let r = http
        .post(format!("{base}/v1/worker/runs/{run_id}/finish?worker_id={worker}"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({ "status": status, "result": result }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

#[tokio::test]
async fn replay_compare_and_export_trajectories_and_preferences() {
    let env = TestEnv::start().await;
    let http = Client::new();
    register_worker(&http, &env.base_url, "box-1").await;

    // 1) Create, claim, emit snapshot/events/diff, and finish a baseline Claude run.
    let created: Value = http
        .post(format!("{}/v1/runs", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "task": "Fix the retry backoff in webhook.rs",
            "agent": "claude",
            "model": "sonnet",
            "repo": "acme/app",
            "review": "off"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let baseline_id = created["id"].as_str().unwrap().to_string();

    // Replaying while queued must return 409.
    let early = http
        .post(format!("{}/v1/runs/{baseline_id}/replay", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "targets": [{ "agent": "opencode", "model": "openrouter/deepseek/deepseek-v3" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(early.status(), StatusCode::CONFLICT);

    let claimed = claim_next(&http, &env.base_url, "box-1").await;
    assert_eq!(claimed["id"], baseline_id);

    let before_sha = "1111111111111111111111111111111111111111";
    post_events(
        &http,
        &env.base_url,
        "box-1",
        &baseline_id,
        json!([
            { "kind": "snapshot", "payload": { "before": before_sha, "after": "2222222222222222222222222222222222222222" } },
            { "kind": "assistant_text", "payload": { "text": "Updated retry logic (ignore key sk-ant-api03-secretvalue1234567890)." } },
            { "kind": "tool_use", "payload": { "name": "Edit", "summary": "src/webhook.rs" } },
            {
                "kind": "diff",
                "payload": {
                    "total": {
                        "file_count": 1,
                        "additions": 12,
                        "deletions": 3,
                        "patch": "@@ -1,3 +1,12 @@\n+retry_with_backoff();"
                    }
                }
            }
        ]),
    )
    .await;

    finish_run(
        &http,
        &env.base_url,
        "box-1",
        &baseline_id,
        "succeeded",
        json!({
            "model": "claude-sonnet-4-6",
            "total_cost_usd": 0.42,
            "usage": { "input": 10000, "output": 1500, "cache_read": 0, "cache_write": 0 }
        }),
    )
    .await;

    // 2) Replay baseline against 2 candidates: opencode (deepseek-v3) and codex.
    let replay_resp = http
        .post(format!("{}/v1/runs/{baseline_id}/replay", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "targets": [
                { "agent": "opencode", "model": "openrouter/deepseek/deepseek-v3" },
                { "agent": "codex", "model": "" }
            ],
            "reviewer": { "agent": "claude", "model": "sonnet" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay_resp.status(), StatusCode::CREATED);
    let bench: Value = replay_resp.json().await.unwrap();
    let bench_id = bench["id"].as_str().unwrap().to_string();
    let entries = bench["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["is_baseline"], true);
    assert_eq!(entries[0]["run_id"], baseline_id);
    assert_eq!(entries[1]["agent"], "opencode");
    assert_eq!(entries[1]["used_snapshot"], true);
    assert_eq!(entries[2]["agent"], "codex");
    assert_eq!(entries[2]["used_snapshot"], true);

    let opencode_run_id = entries[1]["run_id"].as_str().unwrap().to_string();
    let codex_run_id = entries[2]["run_id"].as_str().unwrap().to_string();

    // 3) Claim and finish candidate 1 (opencode) -> triggers automatic Claude review with verdict = ship.
    let c1 = claim_next(&http, &env.base_url, "box-1").await;
    assert_eq!(c1["id"], opencode_run_id);
    assert_eq!(c1["fork_commit"], before_sha);
    post_events(
        &http,
        &env.base_url,
        "box-1",
        &opencode_run_id,
        json!([
            { "kind": "assistant_text", "payload": { "text": "Implemented exponential backoff in webhook.rs." } },
            { "kind": "diff", "payload": { "total": { "file_count": 1, "additions": 10, "deletions": 2, "patch": "+backoff()" } } }
        ]),
    )
    .await;
    finish_run(
        &http,
        &env.base_url,
        "box-1",
        &opencode_run_id,
        "succeeded",
        json!({
            "model": "openrouter/deepseek/deepseek-v3",
            "usage": { "input": 10000, "output": 1000 }
        }),
    )
    .await;

    // 4) Claim and finish candidate 2 (codex) as failed, and the judge's reviews of the
    // original (queued with the benchmark) and of opencode.
    let mut review_id = String::new();
    let mut original_reviewed = false;
    for _ in 0..3 {
        let claimed_item = claim_next(&http, &env.base_url, "box-1").await;
        let rid = claimed_item["id"].as_str().unwrap().to_string();
        if rid == codex_run_id {
            finish_run(
                &http,
                &env.base_url,
                "box-1",
                &codex_run_id,
                "failed",
                json!({ "error": "cargo test failed" }),
            )
            .await;
        } else {
            if claimed_item["review_of"] == baseline_id {
                original_reviewed = true;
            } else {
                assert_eq!(claimed_item["review_of"], opencode_run_id);
                review_id = rid.clone();
            }
            let verdict_json = json!({
                "verdict": "ship",
                "summary": "Clean retry backoff, tests pass.",
                "reasons": [],
                "checks": [{ "name": "cargo test", "ok": true, "note": "12 passed" }]
            });
            post_events(
                &http,
                &env.base_url,
                "box-1",
                &rid,
                json!([
                    { "kind": "assistant_text", "payload": { "text": format!("```json\n{}\n```", verdict_json) } }
                ]),
            )
            .await;
            finish_run(&http, &env.base_url, "box-1", &rid, "succeeded", json!({})).await;
        }
    }
    assert!(original_reviewed, "the judge reviews the original too");
    assert!(!review_id.is_empty(), "expected automatic cross-model review for opencode run");

    // 5) Fetch benchmark detail and verify verdict, cost, and diff stats.
    let detail: Value = http
        .get(format!("{}/v1/benchmarks/{bench_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let d_entries = detail["entries"].as_array().unwrap();
    assert_eq!(d_entries[0]["diff_files"], 1);
    assert_eq!(d_entries[0]["diff_added"], 12);
    assert_eq!(d_entries[0]["cost_usd"], 0.42);
    assert_eq!(d_entries[1]["verdict"]["verdict"], "ship");
    assert!(d_entries[1]["cost_usd"].as_f64().unwrap() > 0.0);
    assert_eq!(d_entries[2]["status"], "failed");
    // The explicit reviewer is the judge, and the opencode entry's review came from it.
    assert_eq!(detail["judge"]["agent"], "claude");
    assert_eq!(detail["judge"]["model"], "sonnet");
    assert_eq!(detail["judges_differ"], false);
    assert_eq!(d_entries[1]["judge_matches"], true);
    // Forks from the baseline's snapshot started where it did.
    assert_eq!(d_entries[1]["same_start"], true);

    // 6) List benchmarks filtered by repo.
    let listed: Value = http
        .get(format!("{}/v1/benchmarks?repo=acme/app", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);

    // 7) Export trajectories JSONL and verify redaction.
    let traj_text = http
        .get(format!("{}/v1/export/trajectories?benchmark_id={bench_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!traj_text.contains("sk-ant-api03-secretvalue1234567890"), "secrets must be redacted");
    let traj_lines: Vec<Value> = traj_text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(traj_lines.len(), 3);
    assert_eq!(traj_lines[0]["schema"], "sidefleet.trajectory.v1");

    // 8) Export preferences JSONL: opencode (ship) + baseline (succeeded) paired against codex (failed).
    let pref_text = http
        .get(format!("{}/v1/export/trajectories?benchmark_id={bench_id}&format=preferences", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let pref_lines: Vec<Value> = pref_text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(!pref_lines.is_empty());
    assert_eq!(pref_lines[0]["schema"], "sidefleet.preference.v1");

    // 9) Delete benchmark (underlying runs remain).
    let del = http
        .delete(format!("{}/v1/benchmarks/{bench_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::NO_CONTENT);

    let still_exists = http
        .get(format!("{}/v1/runs/{baseline_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(still_exists.status(), StatusCode::OK);
}

#[tokio::test]
async fn create_benchmark_from_new_task_queues_all_targets_with_baseline() {
    let env = TestEnv::start().await;
    let http = Client::new();
    register_worker(&http, &env.base_url, "box-1").await;

    // Fewer than 2 models on a new task must fail with 400.
    let too_few = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Add rate limiting to POST /v1/login",
            "targets": [{ "agent": "claude", "model": "sonnet" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(too_few.status(), StatusCode::BAD_REQUEST);

    // 2 models succeeds: targets[0] is baseline (position 0), targets[1] is candidate (position 1).
    let resp = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Add rate limiting to POST /v1/login",
            "targets": [
                { "agent": "claude", "model": "sonnet" },
                { "agent": "opencode", "model": "openrouter/deepseek/deepseek-v3" }
            ],
            "reviewer": "auto",
            "permission_mode": "acceptEdits"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created: Value = resp.json().await.unwrap();
    let entries = created["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["is_baseline"], true);
    assert_eq!(entries[0]["agent"], "claude");
    assert_eq!(entries[0]["status"], "queued");
    assert_eq!(created["source_run_id"], entries[0]["run_id"]);
    assert_eq!(entries[1]["is_baseline"], false);
    assert_eq!(entries[1]["agent"], "opencode");
    assert_eq!(entries[1]["status"], "queued");
}

#[tokio::test]
async fn new_task_benchmark_has_one_judge_for_every_entry() {
    let env = TestEnv::start().await;
    let http = Client::new();
    register_worker(&http, &env.base_url, "box-1").await;

    let resp = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Add rate limiting to POST /v1/login",
            "targets": [
                { "agent": "claude", "model": "sonnet" },
                { "agent": "opencode", "model": "openrouter/deepseek/deepseek-v3" },
                { "agent": "codex", "model": "" }
            ],
            "reviewer": "auto",
            "permission_mode": "acceptEdits"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created: Value = resp.json().await.unwrap();
    // Every agent the machine has is an entry, so "auto" settles on the first in
    // fallback order: Codex judges all three, its own entry included.
    assert_eq!(created["judge"]["agent"], "codex");
    let ids: Vec<String> = created["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["run_id"].as_str().unwrap().to_string())
        .collect();

    let tree_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let tree_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let (mut work_done, mut reviews_done) = (0, 0);
    while work_done + reviews_done < 6 {
        let claimed = claim_next(&http, &env.base_url, "box-1").await;
        let id = claimed["id"].as_str().expect("a queued run to claim").to_string();
        if claimed["review_of"].is_null() {
            // The codex entry started from different files than the other two.
            let tree = if id == ids[2] { tree_b } else { tree_a };
            post_events(
                &http,
                &env.base_url,
                "box-1",
                &id,
                json!([{ "kind": "snapshot", "payload": {
                    "before": "1111111111111111111111111111111111111111",
                    "after": "2222222222222222222222222222222222222222",
                    "before_tree": tree
                } }]),
            )
            .await;
            finish_run(&http, &env.base_url, "box-1", &id, "succeeded", json!({ "usage": { "input": 100, "output": 10 } })).await;
            work_done += 1;
        } else {
            assert_eq!(claimed["agent"], "codex", "every entry is reviewed by the judge");
            let verdict = json!({ "verdict": "ship", "summary": "Looks right.", "reasons": [], "checks": [] });
            post_events(
                &http,
                &env.base_url,
                "box-1",
                &id,
                json!([{ "kind": "assistant_text", "payload": { "text": format!("```json\n{verdict}\n```") } }]),
            )
            .await;
            finish_run(&http, &env.base_url, "box-1", &id, "succeeded", json!({})).await;
            reviews_done += 1;
        }
    }

    let detail: Value = http
        .get(format!("{}/v1/benchmarks/{}", env.base_url, created["id"].as_str().unwrap()))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["judges_differ"], false);
    let entries = detail["entries"].as_array().unwrap();
    for e in entries {
        assert_eq!(e["review_agent"], "codex");
        assert_eq!(e["judge_matches"], true);
    }
    assert_eq!(entries[0]["self_judged"], false);
    assert_eq!(entries[2]["self_judged"], true, "codex judged its own entry");
    assert_eq!(entries[0]["same_start"], true);
    assert_eq!(entries[1]["same_start"], true);
    assert_eq!(entries[2]["same_start"], false);
}

/// Create a task on box-1, run it and finish it with a snapshot and a one-file diff.
async fn finished_task(http: &Client, base: &str, task: &str, extra: Value) -> String {
    let mut body = json!({ "task": task, "agent": "claude", "model": "sonnet", "repo": "acme/app", "isolation": "worktree", "review": "off" });
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let created: Value = http.post(format!("{base}/v1/runs")).bearer_auth(DEV_KEY).json(&body).send().await.unwrap().json().await.unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    let claimed = claim_next(http, base, "box-1").await;
    assert_eq!(claimed["id"], id);
    let session = json!({ "kind": "init", "payload": { "session_id": format!("author-{id}") } });
    post_events(http, base, "box-1", &id, json!([session])).await;
    finish_work(http, base, &id).await;
    id
}

async fn finish_work(http: &Client, base: &str, id: &str) {
    post_events(
        http,
        base,
        "box-1",
        id,
        json!([
            { "kind": "assistant_text", "payload": { "text": "Done." } },
            { "kind": "snapshot", "payload": { "before": "1".repeat(40), "after": "2".repeat(40), "before_tree": "a".repeat(40) } },
            { "kind": "diff", "payload": { "total": { "file_count": 1, "additions": 2, "deletions": 1, "patch": "+x" } } }
        ]),
    )
    .await;
    finish_run(http, base, "box-1", id, "succeeded", json!({ "session_id": format!("author-{id}"), "total_cost_usd": 0.5 })).await;
}

async fn finish_review(http: &Client, base: &str, id: &str, verdict: &str) {
    let verdict = json!({ "verdict": verdict, "summary": "s", "reasons": [], "checks": [] });
    post_events(http, base, "box-1", id, json!([{ "kind": "assistant_text", "payload": { "text": format!("```json\n{verdict}\n```") } }])).await;
    finish_run(http, base, "box-1", id, "succeeded", json!({})).await;
}

async fn get_json(http: &Client, url: String) -> Value {
    http.get(url).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap()
}

#[tokio::test]
async fn a_batch_replays_past_tasks_with_one_blind_judge_and_adds_them_up() {
    let env = TestEnv::start().await;
    let (http, base) = (Client::new(), env.base_url.clone());
    register_worker(&http, &base, "box-1").await;

    let mut tasks = Vec::new();
    for i in 0..5 {
        tasks.push(finished_task(&http, &base, &format!("Fix bug {i} and open a PR"), json!({})).await);
    }
    // One already has an ordinary review by the agent that will judge. That reviewer knew who did
    // the work, so its verdict doesn't count.
    let review = |id: String| http.post(format!("{base}/v1/runs/{id}/review")).bearer_auth(DEV_KEY).json(&json!({ "agent": "codex" })).send();
    assert_eq!(review(tasks[1].clone()).await.unwrap().status(), StatusCode::ACCEPTED);
    let ordinary = claim_next(&http, &base, "box-1").await;
    assert!(ordinary["task"].as_str().unwrap().contains("reviewing work Claude Code just did"));
    finish_review(&http, &base, ordinary["id"].as_str().unwrap(), "start_over").await;
    // Not replayable: read-only, and one that worked in the checkout.
    let plan = finished_task(&http, &base, "Explain the code", json!({ "permission_mode": "plan" })).await;
    finished_task(&http, &base, "Edit in place", json!({ "isolation": "checkout" })).await;

    let listed = get_json(&http, format!("{base}/v1/benchmarks/replayable?repo=acme/app")).await;
    let ids: Vec<&str> = listed.as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(ids, tasks.iter().rev().map(String::as_str).collect::<Vec<_>>(), "newest first, fair ones only");

    let start = |body: Value| http.post(format!("{base}/v1/benchmarks/batches")).bearer_auth(DEV_KEY).json(&body).send();
    let target = json!([{ "agent": "opencode", "model": "ollama/qwen3-coder:32b" }]);
    for (why, body) in [
        ("no tasks", json!({ "run_ids": [], "targets": target })),
        ("a task that can't be replayed", json!({ "run_ids": [plan], "targets": target })),
        ("no reviewer", json!({ "run_ids": tasks, "targets": target, "reviewer": "off" })),
        ("an agent the machine lacks", json!({ "run_ids": tasks, "targets": [{ "agent": "antigravity", "model": "" }] })),
        ("a judge the machine lacks", json!({ "run_ids": tasks, "targets": target, "reviewer": { "agent": "antigravity", "model": "" } })),
        ("the same model twice", json!({ "run_ids": tasks, "targets": [target[0], target[0]] })),
    ] {
        assert_eq!(start(body).await.unwrap().status(), StatusCode::BAD_REQUEST, "{why}");
    }

    let inbox_before = get_json(&http, format!("{base}/v1/inbox")).await.to_string();
    assert!(inbox_before.contains(&tasks[2]));
    let judge = json!({ "agent": "codex", "model": "" });
    let resp = start(json!({ "run_ids": tasks, "targets": target, "reviewer": judge })).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let batch: Value = resp.json().await.unwrap();
    let batch_id = batch["id"].as_str().unwrap();
    assert_eq!(batch["benchmarks"].as_array().unwrap().len(), 5);
    assert_eq!(batch["active"], true);
    assert_eq!(batch["standings"][0]["outcome"], "running");

    // Your own new task goes ahead of everything the batch queued before it, reviews included.
    let mine: Value = http
        .post(format!("{base}/v1/runs"))
        .bearer_auth(DEV_KEY)
        .json(&json!({ "task": "Urgent", "agent": "codex", "repo": "acme/app", "review": "off" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let first = claim_next(&http, &base, "box-1").await;
    assert_eq!(first["id"], mine["id"]);
    finish_run(&http, &base, "box-1", mine["id"].as_str().unwrap(), "succeeded", json!({})).await;

    let (mut replays, mut reviews) = (0, 0);
    for _ in 0..15 {
        let run = claim_next(&http, &base, "box-1").await;
        let id = run["id"].as_str().expect("a queued run").to_string();
        if run["review_of"].is_null() {
            replays += 1;
            assert_eq!(run["fork_commit"], "1".repeat(40));
            assert!(run["context"].as_str().unwrap().contains("do not push"));
            finish_work(&http, &base, &id).await;
        } else {
            reviews += 1;
            assert_eq!(run["agent"], "codex");
            assert!(run["resume_session_id"].is_null(), "the judge starts fresh: {run}");
            assert!(run["context"].is_null(), "the judge doesn't read the conversation: {run}");
            let prompt = run["task"].as_str().unwrap();
            assert!(!prompt.contains("Claude Code") && !prompt.contains("opencode"), "blind: {prompt}");
            // The originals ship 4 of 5, the replays all 5.
            finish_review(&http, &base, &id, if run["review_of"] == tasks[0] { "fix" } else { "ship" }).await;
        }
    }
    assert_eq!((replays, reviews), (5, 10));

    let done = get_json(&http, format!("{base}/v1/benchmarks/batches/{batch_id}")).await;
    let s = &done["standings"][0];
    assert_eq!(done["active"], false);
    assert_eq!((s["shipped"].as_i64(), s["paired"].as_i64(), s["original_shipped"].as_i64()), (Some(5), Some(5), Some(4)));
    assert_eq!(s["outcome"], "holds_up");
    let list = get_json(&http, format!("{base}/v1/benchmarks")).await;
    assert_eq!(list[0]["batch_id"], batch_id);
    assert_eq!(list[0]["batch_size"], 5);

    // Finished replays stay out of the task list and the inbox.
    let runs = get_json(&http, format!("{base}/v1/runs")).await;
    assert!(runs.as_array().unwrap().iter().all(|r| r["forked_from"].is_null()), "{runs}");
    // Judging an original doesn't move it up the list or change the agent shown on it.
    for r in runs.as_array().unwrap() {
        if r["id"] != tasks[1] {
            assert_eq!((&r["last_activity_at"], &r["latest_agent"]), (&r["finished_at"], &r["agent"]), "{r}");
        }
    }
    let inbox = get_json(&http, format!("{base}/v1/inbox")).await.to_string();
    let replay_id = done["benchmarks"][0]["entries"][1]["run_id"].as_str().unwrap();
    assert!(!inbox.contains(replay_id), "{inbox}");
    assert!(inbox.contains(&tasks[2]), "a task you haven't looked at still waits for you: {inbox}");

    // A task of a batch isn't removed on its own, which would leave its replays behind.
    let one = format!("{base}/v1/benchmarks/{}", done["benchmarks"][0]["id"].as_str().unwrap());
    assert_eq!(http.delete(one).bearer_auth(DEV_KEY).send().await.unwrap().status(), StatusCode::CONFLICT);
    // The list never shows part of a batch.
    let short = get_json(&http, format!("{base}/v1/benchmarks?limit=2")).await;
    assert_eq!(short.as_array().unwrap().len(), 5);

    // A second batch reuses the judge's verdicts on the originals, and stops on request.
    let again: Value = start(json!({ "run_ids": tasks, "targets": target, "reviewer": judge })).await.unwrap().json().await.unwrap();
    assert!(again["benchmarks"].as_array().unwrap().iter().all(|b| b["entries"][0]["review_status"] == "succeeded"));
    let url = format!("{base}/v1/benchmarks/batches/{}", again["id"].as_str().unwrap());
    let stopped: Value = http.post(format!("{url}/stop")).bearer_auth(DEV_KEY).send().await.unwrap().json().await.unwrap();
    assert_eq!(stopped["active"], false);
    assert_eq!(stopped["standings"][0]["left_out"], 5);
    assert_eq!(http.delete(&url).bearer_auth(DEV_KEY).send().await.unwrap().status(), StatusCode::NO_CONTENT);
    assert_eq!(http.get(&url).bearer_auth(DEV_KEY).send().await.unwrap().status(), StatusCode::NOT_FOUND);
    let runs = get_json(&http, format!("{base}/v1/runs")).await;
    assert!(runs.as_array().unwrap().iter().all(|r| r["forked_from"].is_null()), "a removed batch's replays are archived");
}

#[tokio::test]
async fn a_batch_judge_never_continues_the_authors_session_and_stopping_leaves_nothing_behind() {
    let env = TestEnv::start().await;
    let (http, base) = (Client::new(), env.base_url.clone());
    register_worker(&http, &base, "box-1").await;
    let task = finished_task(&http, &base, "Fix it", json!({ "permission_mode": "ask" })).await;

    // The judge is the author's own agent, and the original was made in "Ask me" mode.
    let body = json!({
        "run_ids": [task],
        "targets": [{ "agent": "opencode", "model": "ollama/qwen3-coder:32b" }],
        "reviewer": { "agent": "claude", "model": "sonnet" }
    });
    let batch: Value =
        http.post(format!("{base}/v1/benchmarks/batches")).bearer_auth(DEV_KEY).json(&body).send().await.unwrap().json().await.unwrap();
    let url = format!("{base}/v1/benchmarks/batches/{}", batch["id"].as_str().unwrap());
    let (mut replay, mut judged) = (None, false);
    for _ in 0..2 {
        let run = claim_next(&http, &base, "box-1").await;
        if run["review_of"] == task {
            assert!(run["resume_session_id"].is_null() && run["context"].is_null(), "{run}");
            assert_eq!(run["permission_mode"], "acceptEdits", "nobody is there to answer the judge either");
            finish_review(&http, &base, run["id"].as_str().unwrap(), "ship").await;
            judged = true;
        } else {
            assert_eq!(run["permission_mode"], "acceptEdits", "a read-only replay couldn't change a file");
            replay = Some(run["id"].as_str().unwrap().to_string());
        }
    }
    assert!(judged);
    let replay = replay.expect("the replay ran");

    // It finishes just as someone presses Stop: no review is queued after that.
    http.post(format!("{url}/stop")).bearer_auth(DEV_KEY).send().await.unwrap();
    finish_work(&http, &base, &replay).await;
    assert!(claim_next(&http, &base, "box-1").await.is_null());
    let done = get_json(&http, url.clone()).await;
    assert_eq!(done["active"], false);
    assert_eq!(done["standings"][0]["original_self_judged"], false, "nothing was compared: {done}");

    assert_eq!(http.delete(&url).bearer_auth(DEV_KEY).send().await.unwrap().status(), StatusCode::NO_CONTENT);
    let runs = get_json(&http, format!("{base}/v1/runs")).await;
    assert_eq!(runs.as_array().unwrap().len(), 1, "only the original is left: {runs}");
}

#[tokio::test]
async fn batches_of_the_same_task_dont_depend_on_each_other() {
    let env = TestEnv::start().await;
    let (http, base) = (Client::new(), env.base_url.clone());
    register_worker(&http, &base, "box-1").await;
    let task = finished_task(&http, &base, "Fix it", json!({})).await;
    let start = |effort: Value| {
        let body = json!({
            "run_ids": [task],
            "targets": [{ "agent": "opencode", "model": "ollama/qwen3-coder:32b" }],
            "reviewer": { "agent": "codex", "model": "", "effort": effort }
        });
        let (http, base) = (http.clone(), base.clone());
        async move {
            let r = http.post(format!("{base}/v1/benchmarks/batches")).bearer_auth(DEV_KEY).json(&body).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::CREATED);
            let batch: Value = r.json().await.unwrap();
            format!("{base}/v1/benchmarks/batches/{}", batch["id"].as_str().unwrap())
        }
    };
    let stop = |url: String| http.post(format!("{url}/stop")).bearer_auth(DEV_KEY).send();

    // Stopping the first leaves the second its own review of the original.
    let (first, second) = (start(json!("low")).await, start(json!("low")).await);
    assert_eq!(stop(first).await.unwrap().status(), StatusCode::OK);
    for _ in 0..3 {
        let run = claim_next(&http, &base, "box-1").await;
        let id = run["id"].as_str().expect("a queued run").to_string();
        if run["review_of"].is_null() {
            finish_work(&http, &base, &id).await;
        } else {
            assert_eq!(run["pinned_worker_id"], "box-1", "it needs this machine's files: {run}");
            finish_review(&http, &base, &id, "ship").await;
        }
    }
    assert!(claim_next(&http, &base, "box-1").await.is_null());
    let done = get_json(&http, second.clone()).await;
    assert_eq!((&done["active"], &done["standings"][0]["paired"]), (&json!(false), &json!(1)), "{done}");

    // A judge at another effort is another judge, and stopping it doesn't undo the verdict there was.
    let third = start(json!("high")).await;
    assert_eq!(stop(third.clone()).await.unwrap().status(), StatusCode::OK);
    let third = get_json(&http, third).await;
    let original = &third["benchmarks"][0]["entries"][0];
    assert_eq!((&original["review_status"], &original["verdict"]), (&json!("stopped"), &Value::Null), "{third}");
    assert_eq!(get_json(&http, second).await["standings"][0]["paired"], 1);
}

#[tokio::test]
async fn a_message_behind_a_batch_review_doesnt_wait_for_the_whole_batch() {
    let env = TestEnv::start().await;
    let (http, base) = (Client::new(), env.base_url.clone());
    register_worker(&http, &base, "box-1").await;
    let mut tasks = Vec::new();
    for i in 0..3 {
        tasks.push(finished_task(&http, &base, &format!("Fix bug {i}"), json!({})).await);
    }
    let body = json!({
        "run_ids": tasks,
        "targets": [{ "agent": "opencode", "model": "ollama/qwen3-coder:32b" }],
        "reviewer": { "agent": "codex", "model": "" }
    });
    let r = http.post(format!("{base}/v1/benchmarks/batches")).bearer_auth(DEV_KEY).json(&body).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let message = json!({ "task": "Also update the docs" });
    let r = http.post(format!("{base}/v1/runs/{}/messages", tasks[1])).bearer_auth(DEV_KEY).json(&message).send().await.unwrap();
    assert!(r.status().is_success(), "{}", r.status());

    let review = claim_next(&http, &base, "box-1").await;
    assert_eq!(review["review_of"], tasks[1].as_str(), "{review}");
    finish_review(&http, &base, review["id"].as_str().unwrap(), "ship").await;
    let mine = claim_next(&http, &base, "box-1").await;
    assert_eq!(mine["task"], "Also update the docs", "{mine}");
}
