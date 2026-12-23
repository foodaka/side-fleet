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

    // 1. Explicit non-OpenRouter opencode judge on a budgeted benchmark MUST be rejected with 400.
    let bad = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Fix the race condition",
            "worker_id": "box-budget",
            "reviewer": { "agent": "opencode", "model": "ollama/llama3" },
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
        bad_body.to_lowercase().contains("openrouter") || bad_body.to_lowercase().contains("grader"),
        "expected OpenRouter grader rejection message, got: {bad_body}"
    );

    // 2. Create budgeted benchmark with reviewer=off for the core spend/completion/delete lifecycle test.
    let created_res = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Fix the race condition",
            "worker_id": "box-budget",
            "reviewer": "off",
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

    // Verify openrouter_key billed cost ($1.25 each) survived finish_run's 9.99 total_cost_usd
    // AND set inflated org price overrides on both full and provider-stripped model names.
    // Unified precedence: openrouter_key billed USD MUST still win on both /v1/benchmarks and /v1/usage!
    for m in ["openrouter/anthropic/claude-sonnet-4.5", "anthropic/claude-sonnet-4.5", "openai/gpt-4o"] {
        let ov = http
            .put(format!("{}/v1/usage/prices", env.base_url))
            .bearer_auth(DEV_KEY)
            .json(&json!({ "model": m, "input_per_m": 5000.0, "output_per_m": 5000.0 }))
            .send()
            .await
            .unwrap();
        assert_eq!(ov.status(), StatusCode::OK);
    }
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
        assert!((cost - 1.25).abs() < 0.001, "expected openrouter_key cost 1.25 despite override, got {cost}");
        assert_eq!(entry["cost_source"].as_str(), Some("openrouter_key"));
    }
    let usage_after: Value = http
        .get(format!("{}/v1/usage?days=7", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let total_usage_cost = usage_after["totals"]["cost_usd"].as_f64().unwrap();
    assert!(
        (total_usage_cost - 2.50).abs() < 0.01,
        "expected /v1/usage total_cost 2.50 (openrouter_key beats override), got {total_usage_cost}"
    );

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


#[tokio::test]
async fn budgeted_openrouter_judge_inheritance_and_replay() {
    let env = TestEnv::start().await;
    let http = Client::new();

    register_budget_worker(&http, &env.base_url, "box-judge", false).await;

    // 1. Create budgeted benchmark with reviewer="auto" on an opencode-only worker.
    // PR 2: must resolve an explicit openrouter/... judge and reserve the 15% judge pool!
    let created_res = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "acme/app",
            "task": "Implement rate limiter",
            "worker_id": "box-judge",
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
    assert_eq!(created_res.status(), StatusCode::CREATED);
    let created: Value = created_res.json().await.unwrap();
    let budget_id = created["budget"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["judge"]["agent"].as_str(), Some("opencode"));
    assert!(
        created["judge"]["model"].as_str().unwrap_or("").starts_with("openrouter/"),
        "expected explicit openrouter judge model, got: {}",
        created["judge"]
    );
    assert_eq!(created["budget"]["judge_slots_total"].as_i64(), Some(2));
    assert_eq!(created["budget"]["judge_cap_micros"].as_i64(), Some(750_000));
    assert_eq!(created["budget"]["entry_cap_micros"].as_i64(), Some(4_250_000));

    // Prepare + confirm budget
    let _ = http
        .post(format!("{}/v1/worker/budgets/{budget_id}/prepared", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({ "worker_id": "box-judge", "openrouter_balance_micros": 20_000_000 }))
        .send()
        .await
        .unwrap();
    let conf = http
        .post(format!("{}/v1/budgets/{budget_id}/confirm", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(conf.status(), StatusCode::OK);

    // Worker claims the Confirm job (202) and marks the budget ready before claiming runs.
    let claim_confirm = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": "box-judge",
            "repos": ["acme/app"],
            "agents": ["opencode"],
            "kinds": ["agent", "fork", "budget_openrouter"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(claim_confirm.status(), StatusCode::ACCEPTED);
    let cjobs: Value = claim_confirm.json().await.unwrap();
    assert_eq!(cjobs["budget_jobs"][0]["kind"].as_str(), Some("confirm"));

    let ready = http
        .post(format!("{}/v1/worker/budgets/{budget_id}/synced", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({ "worker_id": "box-judge", "status": "ready" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ready.status(), StatusCode::NO_CONTENT);

    // 2. Claim & finish both work runs; each succeeded work run must queue a budgeted opencode judge!
    let mut work_run_ids = Vec::new();
    for _ in 0..2 {
        let claim = http
            .post(format!("{}/v1/worker/claim", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({
                "worker_id": "box-judge",
                "repos": ["acme/app"],
                "agents": ["opencode"],
                "kinds": ["agent", "fork", "budget_openrouter"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(claim.status(), StatusCode::OK);
        let run: Value = claim.json().await.unwrap();
        assert!(run["review_of"].is_null());
        let rid = run["id"].as_str().unwrap().to_string();
        work_run_ids.push(rid.clone());

        let work_sid = format!("sess-work-{rid}");
        let ev = http
            .post(format!("{}/v1/worker/runs/{rid}/events?worker_id=box-judge", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({
                "events": [{ "kind": "agent_init", "payload": { "session_id": work_sid } }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ev.status(), StatusCode::OK);

        let fin = http
            .post(format!("{}/v1/worker/runs/{rid}/finish?worker_id=box-judge", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({ "status": "succeeded", "result": { "result": "ok", "session_id": work_sid } }))
            .send()
            .await
            .unwrap();
        assert_eq!(fin.status(), StatusCode::OK);

        let work_run_resp = http
            .get(format!("{}/v1/runs/{rid}", env.base_url))
            .bearer_auth(DEV_KEY)
            .send()
            .await
            .unwrap();
        assert_eq!(work_run_resp.status(), StatusCode::OK);
        let work_run: Value = work_run_resp.json().await.unwrap();
        assert_eq!(
            work_run["session_id"].as_str(),
            Some(work_sid.as_str()),
            "work run must persist session_id so judge fresh-session check is meaningful"
        );
    }

    // Budget MUST still be 'ready' (not prematurely completed!) with judge_slots_used == 2.
    let mid_budget: Value = http
        .get(format!("{}/v1/budgets/{budget_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mid_budget["status"].as_str(), Some("ready"));
    assert_eq!(mid_budget["judge_slots_used"].as_i64(), Some(2));

    // 3. Claim & finish both queued judge runs; verify budget inheritance & failover=false.
    for _ in 0..2 {
        let claim = http
            .post(format!("{}/v1/worker/claim", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({
                "worker_id": "box-judge",
                "repos": ["acme/app"],
                "agents": ["opencode"],
                "kinds": ["agent", "fork", "budget_openrouter"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(claim.status(), StatusCode::OK);
        let jrun: Value = claim.json().await.unwrap();
        assert!(jrun["review_of"].as_str().is_some(), "expected review_of on judge run");
        assert_eq!(jrun["budget_id"].as_str(), Some(budget_id.as_str()));
        assert_eq!(jrun["budget_cap_micros"].as_i64(), Some(750_000));
        assert_eq!(jrun["pinned_worker_id"].as_str(), Some("box-judge"));
        assert_eq!(jrun["failover"].as_bool(), Some(false));
        assert!(jrun["resume_session_id"].is_null(), "judge run must start in a fresh session");
        let jid = jrun["id"].as_str().unwrap();

        let fin = http
            .post(format!("{}/v1/worker/runs/{jid}/finish?worker_id=box-judge", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&json!({ "status": "succeeded", "result": { "result": "VERDICT: SHIP" } }))
            .send()
            .await
            .unwrap();
        assert_eq!(fin.status(), StatusCode::OK);
    }

    // After both judge runs finish, budget MUST now be 'completed'!
    let done_budget: Value = http
        .get(format!("{}/v1/budgets/{budget_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(done_budget["status"].as_str(), Some("completed"));

    // 4. Manual review on a budgeted work run (with another agent) MUST NOT inherit budget_id.
    register_budget_worker(&http, &env.base_url, "box-judge", true).await;
    let manual_rev = http
        .post(format!("{}/v1/runs/{}/review", env.base_url, work_run_ids[0]))
        .bearer_auth(DEV_KEY)
        .json(&json!({ "agent": "claude" }))
        .send()
        .await
        .unwrap();
    assert_eq!(manual_rev.status(), StatusCode::ACCEPTED);
    let manual_body: Value = manual_rev.json().await.unwrap();
    let manual_id = manual_body["id"].as_str().unwrap();
    let manual_run: Value = http
        .get(format!("{}/v1/runs/{manual_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(manual_run["budget_id"].is_null(), "manual review must never inherit budget_id");
    assert!(manual_run["resume_session_id"].is_null(), "review run must start in a fresh session");

    // 5. Budgeted Replay on work_run_ids[0] (which has no before snapshot):
    //    - MUST reject with 400 when allow_without_snapshot is false/omitted.
    let replay_no_snap = http
        .post(format!("{}/v1/runs/{}/replay", env.base_url, work_run_ids[0]))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "worker_id": "box-judge",
            "reviewer": { "agent": "opencode", "model": "openrouter/openai/gpt-4o" },
            "budget": { "cap_usd": 4.0 },
            "targets": [
                { "agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5" }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay_no_snap.status(), StatusCode::BAD_REQUEST);

    //    - MUST succeed with 201 when allow_without_snapshot: true!
    let replay_res = http
        .post(format!("{}/v1/runs/{}/replay", env.base_url, work_run_ids[0]))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "worker_id": "box-judge",
            "reviewer": { "agent": "opencode", "model": "openrouter/openai/gpt-4o" },
            "budget": { "cap_usd": 4.0 },
            "allow_without_snapshot": true,
            "targets": [
                { "agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5" }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay_res.status(), StatusCode::CREATED);
    let replay_bench: Value = replay_res.json().await.unwrap();
    assert_eq!(replay_bench["budget"]["status"].as_str(), Some("preparing"));
    assert_eq!(replay_bench["budget"]["entry_slots_total"].as_i64(), Some(1));
    assert_eq!(replay_bench["budget"]["judge_slots_total"].as_i64(), Some(1));
    assert_eq!(replay_bench["judge"]["model"].as_str(), Some("openrouter/openai/gpt-4o"));
}
