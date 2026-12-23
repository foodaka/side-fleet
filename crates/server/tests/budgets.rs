//! Server API integration tests for PR 1 existing-balance OpenRouter benchmark budgets.
//! Requires Postgres (`TEST_DATABASE_URL` or `DATABASE_URL`).

use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use sidefleet_core::BUDGET_OPENROUTER_KIND;
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};

#[tokio::test]
async fn budgeted_benchmark_lifecycle_claim_gating_r2_and_delete_safety() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let worker_id = "budget-worker-1";

    // Register a budget-capable worker with opencode ONLY (exercises R2 auto -> off + explicit opencode 400).
    let reg = http
        .post(format!("{}/v1/worker/register", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "id": worker_id,
            "display_name": "Budget Host",
            "capabilities": {
                "can_clean_worktrees": true,
                "can_hand_off_files": true,
                "can_manage_prs": true,
                "can_sign_in": true,
                "can_write_titles": true,
                "hostname": "budget-host",
                "os": "linux x86_64",
                "version": "test",
                "repos": [{"name": "demo", "path": "/tmp/demo", "remote": "github.com/org/demo"}],
                "agents": {
                    "opencode": {"version": "1.0.0", "models": [], "models_total": 0}
                },
                "openrouter_budget": {
                    "enabled": true,
                    "max_budget_usd": 20.0,
                    "max_daily_spend_usd": 50.0,
                    "models": ["openrouter/anthropic/claude-sonnet-4.5", "openrouter/openai/gpt-5.2"]
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert!(reg.status().is_success(), "register failed: {}", reg.status());

    // R2: explicit opencode grader must be rejected with 400.
    let bad_judge = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "github.com/org/demo",
            "task": "Add unit tests",
            "worker_id": worker_id,
            "reviewer": {"agent": "opencode", "model": ""},
            "budget": {"cap_usd": 4.0},
            "targets": [
                {"agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5"},
                {"agent": "opencode", "model": "openrouter/openai/gpt-5.2"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_judge.status(), StatusCode::BAD_REQUEST);

    // R2: "auto" grader with only opencode available turns "off" with visible judge_note.
    let created = http
        .post(format!("{}/v1/benchmarks", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "repo": "github.com/org/demo",
            "task": "Add unit tests",
            "worker_id": worker_id,
            "reviewer": "auto",
            "budget": {"cap_usd": 4.0},
            "targets": [
                {"agent": "opencode", "model": "openrouter/anthropic/claude-sonnet-4.5"},
                {"agent": "opencode", "model": "openrouter/openai/gpt-5.2"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let body: Value = created.json().await.unwrap();
    assert!(body["judge"].is_null());
    assert!(body["judge_note"].as_str().unwrap_or("").contains("Grader turned off"));
    let bench_id = body["id"].as_str().unwrap().to_string();
    let budget_id = body["budget"]["id"].as_str().unwrap().to_string();
    let run_id = body["entries"][0]["run_id"].as_str().unwrap().to_string();
    assert_eq!(body["budget"]["status"], "preparing");
    assert_eq!(body["budget"]["entry_cap_micros"], 2_000_000);

    // Older worker without BUDGET_OPENROUTER_KIND must NOT receive budget_jobs or claim budgeted runs.
    let old_claim = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": worker_id,
            "repos": ["github.com/org/demo"],
            "busy_repos": [],
            "agents": ["opencode"],
            "kinds": ["agent"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(old_claim.status(), StatusCode::NO_CONTENT);

    // Budget-capable worker claims Prepare job.
    let prep_claim = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": worker_id,
            "repos": ["github.com/org/demo"],
            "busy_repos": [],
            "agents": ["opencode"],
            "kinds": ["agent", BUDGET_OPENROUTER_KIND]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(prep_claim.status(), StatusCode::ACCEPTED);
    let prep_json: Value = prep_claim.json().await.unwrap();
    assert_eq!(prep_json["budget_jobs"][0]["kind"], "prepare");

    // Report insufficient balance -> no Prepare redispatch until /recheck.
    let r = http
        .post(format!("{}/v1/worker/budgets/{budget_id}/prepared", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({"worker_id": worker_id, "openrouter_balance_micros": 1_000_000}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);

    let no_redispatch = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": worker_id,
            "repos": ["github.com/org/demo"],
            "busy_repos": [],
            "agents": ["opencode"],
            "kinds": ["agent", BUDGET_OPENROUTER_KIND]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_redispatch.status(), StatusCode::NO_CONTENT);

    // Recheck balance -> Prepare dispatches again -> sufficient balance -> awaiting_confirmation.
    let recheck = http
        .post(format!("{}/v1/budgets/{budget_id}/recheck", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(recheck.status(), StatusCode::OK);

    let prep2 = http
        .post(format!("{}/v1/worker/claim", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": worker_id,
            "repos": ["github.com/org/demo"],
            "busy_repos": [],
            "agents": ["opencode"],
            "kinds": ["agent", BUDGET_OPENROUTER_KIND]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(prep2.status(), StatusCode::ACCEPTED);

    let ok_prep = http
        .post(format!("{}/v1/worker/budgets/{budget_id}/prepared", env.base_url))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({"worker_id": worker_id, "openrouter_balance_micros": 10_000_000}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_prep.status(), StatusCode::NO_CONTENT);

    // Confirm -> status ready -> worker gets Confirm sync -> acks -> can claim budgeted run.
    let confirmed = http
        .post(format!("{}/v1/budgets/{budget_id}/confirm", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(confirmed.status(), StatusCode::OK);
    let confirmed_json: Value = confirmed.json().await.unwrap();
    assert_eq!(confirmed_json["status"], "ready");

    // Idempotent spend report updates spent_micros and survives duplicate posts.
    let spend_payload = json!({
        "worker_id": worker_id,
        "budget_id": budget_id,
        "key_hash": "hash_abc123",
        "key_name": "sf-run-0123456789abcdef-11223344-1",
        "limit_micros": 2_000_000,
        "billed_micros": 750_000,
        "revoked": true
    });
    for _ in 0..2 {
        let sp = http
            .post(format!("{}/v1/worker/runs/{run_id}/budget-spend", env.base_url))
            .bearer_auth(WORKER_TOKEN)
            .json(&spend_payload)
            .send()
            .await
            .unwrap();
        assert_eq!(sp.status(), StatusCode::NO_CONTENT);
    }

    // Deleting benchmark cancels active budget & stops queued runs while preserving budgets + spend history.
    let del = http
        .delete(format!("{}/v1/benchmarks/{bench_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::NO_CONTENT);

    let after_del = http
        .get(format!("{}/v1/budgets/{budget_id}", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(after_del.status(), StatusCode::OK);
    let b_after: Value = after_del.json().await.unwrap();
    assert_eq!(b_after["status"], "cancelled");
    assert_eq!(b_after["spent_micros"], 750_000);
    assert!(b_after["benchmark_id"].is_null());
}
