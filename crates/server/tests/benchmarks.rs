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

    // 4) Claim and finish candidate 2 (codex) as failed, and the automatic review for opencode.
    let mut review_id = String::new();
    for _ in 0..2 {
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
            assert_eq!(claimed_item["review_of"], opencode_run_id);
            review_id = rid;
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
                &review_id,
                json!([
                    { "kind": "assistant_text", "payload": { "text": format!("```json\n{}\n```", verdict_json) } }
                ]),
            )
            .await;
            finish_run(&http, &env.base_url, "box-1", &review_id, "succeeded", json!({})).await;
        }
    }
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
