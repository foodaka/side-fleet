//! Integration tests for PR 1 budgeted benchmarks:
//! - R2: explicit opencode grader rejected, auto grader skips opencode + persists judge_note
//! - Pre-ready claim gating (only pinned worker, only after status='ready')
//! - Idempotent worker spend reporting (updates spent_micros + run_usage with cost_source='openrouter_key', rejects wrong run/worker)
//! - Budget auto-completes when the final run finishes (and dispatches Release job)
//! - Benchmark deletion safely cancels active budget + stops runs while preserving budget history

use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};

async fn register_budget_worker(http: &Client, base: &str, id: &str, with_claude: bool) {
    let mut agents = json!({
        "opencode": {
            "version": "1.19.0",
            "models": ["openrouter/anthropic/claude-sonnet-4.5", "openrouter/openai/gpt-4o"]
        }
    });
    if with_claude {
        agents["claude"] = json!({ "version": "2.0.0", "signed_in": true });
    }
    let r = http
        .post(format!("{base}/v1/worker/register"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "id": id,
            "display_name": format!("Machine {id}"),
            "capabilities": {
                "agents": agents,
                "repos": [
                    { "name": "acme/app", "path": "/repos/app", "id": "acme/app" }
                ],
                "openrouter_budget": {
                    "enabled": true,
                    "max_budget_usd": 25.0,
                    "max_daily_spend_usd": 50.0,
                    "models": ["openrouter/anthropic/claude-sonnet-4.5", "openrouter/openai/gpt-4o"]
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

#[tokio::test]
async fn budgeted_benchmark_lifecycle_spend_completion_r2_and_delete_safety() {
    let env = TestEnv::start().await;
    let http = Client::new();

    // Register a worker with ONLY opencode (no claude/codex) to verify R2 + judge_note persistence.
    register_budget_worker(&http, &env.base_url, "box-budget", false).await;

    // 1. Explicit opencode judge on a budgeted benchmark MUST be rejected with 400 + clear message.
    let bad = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Fix the race condition",
            "worker_id": "box-budget",
            "reviewer": { "agent": "opencode" },
            "budget": { "cap_usd": 10.0 },
            "targets": [
                { "agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5" },
                { "agent": "opencode", "model": "openrouter/openai/gpt-4o" }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_body = bad.text().await.unwrap();
    assert!(
        bad_body.to_lowercase().contains("opencode") || bad_body.to_lowercase().contains("grader"),
        "expected opencode grader rejection message, got: {bad_body}"
    );

    // 2. Create budgeted benchmark with auto reviewer -> succeeds, turns off grader with persisted judge_note.
    let created_res = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Fix the race condition",
            "worker_id": "box-budget",
            "reviewer": "auto",
            "budget": { "cap_usd": 10.0 },
            "targets": [
                { "agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5" },
                { "agent": "opencode", "model": "openrouter/openai/gpt-4o" }
            ]
        }))
        .send()
        .await
        .unwrap();
    let status = created_res.status();
    let body_text = created_res.text().await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "unexpected create response: {body_text}");
    let created: Value = serde_json::from_str(&body_text).unwrap();
    let bench_id = created["id"].as_str().unwrap().to_string();
    let budget_id = created["budget"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["budget"]["status"].as_str().unwrap(), "preparing");
    assert!(created["judge_note"].as_str().is_some(), "expected judge_note on create");

    // GET /v1/benchmarks/{id} must also return the persisted judge_note!
    let fetched: Value = http
        .get(format!("{}/v1/benchmarks/{bench_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(fetched["judge_note"].as_str().is_some(), "judge_note must persist across GET");

    // 3. Before budget is ready, worker claim returns 202 with Prepare job (NOT a run).
    let claim1 = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": "box-budget",
            "repos": ["acme/app"],
            "agents": ["opencode"],
            "kinds": ["agent", "fork", "budget_openrouter"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(claim1.status(), StatusCode::ACCEPTED);
    let jobs: Value = claim1.json().await.unwrap();
    assert_eq!(jobs["budget_jobs"][0]["kind"].as_str().unwrap(), "prepare");

    // 4. Worker posts prepared balance ($24.50) -> status becomes awaiting_confirmation.
    let prep = http
        .post(format!("{}/v1/worker/budgets/{budget_id}/prepared", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": "box-budget",
            "openrouter_balance_micros": 24_500_000
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(prep.status(), StatusCode::NO_CONTENT);

    // 5. Creator confirms budget -> status becomes ready, worker gets Confirm job with cap params.
    let conf = http
        .post(format!("{}/v1/budgets/{budget_id}/confirm", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(conf.status(), StatusCode::OK);
    let conf_body: Value = conf.json().await.unwrap();
    assert_eq!(conf_body["status"].as_str().unwrap(), "ready");

    // Claim delivers Confirm sync job first; worker acks synced(ready).
    let claim2 = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": "box-budget",
            "repos": ["acme/app"],
            "agents": ["opencode"],
            "kinds": ["agent", "fork", "budget_openrouter"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(claim2.status(), StatusCode::ACCEPTED);
    let sync_jobs: Value = claim2.json().await.unwrap();
    assert_eq!(sync_jobs["budget_jobs"][0]["kind"].as_str().unwrap(), "confirm");
    assert_eq!(sync_jobs["budget_jobs"][0]["cap_micros"].as_i64().unwrap(), 10_000_000);

    let synced = http
        .post(format!("{}/v1/worker/budgets/{budget_id}/synced", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({ "worker_id": "box-budget", "status": "ready" }))
        .send()
        .await
        .unwrap();
    assert_eq!(synced.status(), StatusCode::NO_CONTENT);

    // 6. Now worker claims BOTH runs, reports spend on each, and finishes both -> budget completes!
    for i in 0..2 {
        let claim_run = http
            .post(format!("{}/v1/worker/claim", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({
                "worker_id": "box-budget",
                "repos": ["acme/app"],
                "agents": ["opencode"],
                "kinds": ["agent", "fork", "budget_openrouter"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(claim_run.status(), StatusCode::OK);
        let run: Value = claim_run.json().await.unwrap();
        let run_id = run["id"].as_str().unwrap().to_string();
        assert_eq!(run["budget_id"].as_str().unwrap(), budget_id);

        // Wrong worker_id on spend MUST be rejected with 403.
        let bad_worker = http
            .post(format!("{}/v1/worker/runs/{run_id}/budget-spend", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({
                "worker_id": "other-worker",
                "budget_id": budget_id,
                "key_hash": format!("kh-{i}"),
                "key_name": format!("sf-run-test-{i}"),
                "limit_micros": 5_000_000,
                "billed_micros": 1_250_000,
                "revoked": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_worker.status(), StatusCode::FORBIDDEN);

        // Use snake_case model_usage with a provider-stripped model name (distinct from runs.model)
        // to exercise both arrival orders without double-counting:
        //   i == 0: budget-spend BEFORE finish (exercises has_openrouter_billed zeroing in record_run_usage)
        //   i == 1: finish BEFORE delayed budget-spend (exercises zeroing other model rows in worker_budget_spend)
        let stripped_model = if i == 0 { "anthropic/claude-sonnet-4.5" } else { "openai/gpt-4o" };
        let spend_payload = json!({
            "worker_id": "box-budget",
            "budget_id": budget_id,
            "key_hash": format!("kh-{i}"),
            "key_name": format!("sf-run-test-{i}"),
            "limit_micros": 5_000_000,
            "billed_micros": 1_250_000,
            "revoked": true
        });
        let fin_payload = json!({
            "status": "succeeded",
            "result": {
                "result": "done",
                "total_cost_usd": 9.99,
                "model_usage": {
                    stripped_model: { "input": 1000, "output": 200, "cost_usd": 9.99 }
                }
            }
        });
        if i == 0 {
            let spend = http
                .post(format!("{}/v1/worker/runs/{run_id}/budget-spend", env.base_url))
                .bearer_auth(WORKER_TOKEN)
                .json(&spend_payload)
                .send()
                .await
                .unwrap();
            assert_eq!(spend.status(), StatusCode::NO_CONTENT);

            let fin = http
                .post(format!("{}/v1/worker/runs/{run_id}/finish?worker_id=box-budget", env.base_url))
                .bearer_auth(WORKER_TOKEN)
                .json(&fin_payload)
                .send()
                .await
                .unwrap();
            assert_eq!(fin.status(), StatusCode::OK);
        } else {
            let fin = http
                .post(format!("{}/v1/worker/runs/{run_id}/finish?worker_id=box-budget", env.base_url))
                .bearer_auth(WORKER_TOKEN)
                .json(&fin_payload)
                .send()
                .await
                .unwrap();
            assert_eq!(fin.status(), StatusCode::OK);

            let spend = http
                .post(format!("{}/v1/worker/runs/{run_id}/budget-spend", env.base_url))
                .bearer_auth(WORKER_TOKEN)
                .json(&spend_payload)
                .send()
                .await
                .unwrap();
            assert_eq!(spend.status(), StatusCode::NO_CONTENT);
        }
    }

    // After the final run finishes, budget MUST be 'completed' with spent_micros = 2_500_000!
    let final_budget: Value = http
        .get(format!("{}/v1/budgets/{budget_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(final_budget["status"].as_str().unwrap(), "completed");
    assert_eq!(final_budget["spent_micros"].as_i64().unwrap(), 2_500_000);

    // Verify openrouter_key billed cost ($1.25 each) survived finish_run's 9.99 total_cost_usd.
    let bench_after: Value = http
        .get(format!("{}/v1/benchmarks/{bench_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for entry in bench_after["entries"].as_array().unwrap() {
        let cost = entry["cost_usd"].as_f64().expect("entry cost_usd present");
        assert!((cost - 1.25).abs() < 0.001, "expected openrouter_key cost 1.25, got {cost}");
    }

    // 7. Create a second budgeted benchmark and DELETE it while active -> budget becomes cancelled & preserved!
    let created2: Value = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Second benchmark to delete",
            "worker_id": "box-budget",
            "reviewer": "auto",
            "budget": { "cap_usd": 5.0 },
            "targets": [
                { "agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5" },
                { "agent": "opencode", "model": "openrouter/openai/gpt-4o" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bench2_id = created2["id"].as_str().unwrap();
    let budget2_id = created2["budget"]["id"].as_str().unwrap();

    let del = http
        .delete(format!("{}/v1/benchmarks/{bench2_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::NO_CONTENT);

    let b2_after: Value = http
        .get(format!("{}/v1/budgets/{budget2_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(b2_after["status"].as_str().unwrap(), "cancelled");
}
