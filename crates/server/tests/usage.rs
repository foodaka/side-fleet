//! Integration tests for `/v1/usage` and `/v1/usage/prices`.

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
                    "claude": {"version": "2.0.0", "signed_in": true},
                    "codex": {"version": "0.162.0", "signed_in": true},
                    "opencode": {"version": "1.19.0", "models": ["ollama/qwen3-coder:32b"]}
                },
                "repos": [
                    {"name": "acme/app", "path": "/repos/app", "remote": "https://github.com/acme/app.git"},
                    {"name": "acme/api", "path": "/repos/api", "remote": "https://github.com/acme/api.git"}
                ]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

async fn run_and_finish(
    http: &Client,
    base: &str,
    worker: &str,
    agent: &str,
    model: &str,
    repo: &str,
    result: Value,
) {
    let r = http
        .post(format!("{base}/v1/runs"))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "task": format!("task on {agent}"),
            "agent": agent,
            "model": model,
            "repo": repo,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
    let created: Value = r.json().await.unwrap();
    let run_id = created["id"].as_str().unwrap();

    let claim = http
        .post(format!("{base}/v1/worker/claim"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({
            "worker_id": worker,
            "repos": ["acme/app", "acme/api"],
            "agents": ["claude", "codex", "opencode"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(claim.status(), StatusCode::OK);

    let fin = http
        .post(format!("{base}/v1/worker/runs/{run_id}/finish?worker_id={worker}"))
        .bearer_auth(WORKER_TOKEN)
        .json(&json!({"status": "succeeded", "result": result}))
        .send()
        .await
        .unwrap();
    assert_eq!(fin.status(), StatusCode::OK);
}

#[tokio::test]
async fn usage_aggregates_models_costs_filters_and_price_overrides() {
    let env = TestEnv::start().await;
    let http = Client::new();
    register_worker(&http, &env.base_url, "box-1").await;

    // 1) Claude run with Opus + Haiku subagent in `model_usage`.
    run_and_finish(
        &http,
        &env.base_url,
        "box-1",
        "claude",
        "opus",
        "acme/app",
        json!({
            "model": "claude-opus-4-6",
            "total_cost_usd": 0.145,
            "model_usage": {
                "claude-opus-4-6": {"input": 1000, "cache_read": 40000, "cache_write": 3000, "output": 500, "cost_usd": 0.14},
                "claude-haiku-4-5": {"input": 200, "cache_read": 5000, "cache_write": 0, "output": 100, "cost_usd": 0.005}
            }
        }),
    )
    .await;

    // 2) Codex run (no provider cost -> priced via built-in rate table; input includes cache_read).
    run_and_finish(
        &http,
        &env.base_url,
        "box-1",
        "codex",
        "gpt-5.4",
        "acme/api",
        json!({
            "model": "gpt-5.4",
            "total_cost_usd": null,
            "usage": {"input": 100000, "cache_read": 80000, "cache_write": 0, "output": 10000, "reasoning": 2000}
        }),
    )
    .await;

    // 3) OpenCode local Ollama model (unpriced until user sets a custom rate).
    run_and_finish(
        &http,
        &env.base_url,
        "box-1",
        "opencode",
        "ollama/qwen3-coder:32b",
        "acme/app",
        json!({
            "model": "ollama/qwen3-coder:32b",
            "total_cost_usd": 0.0,
            "usage": {"input": 500000, "output": 50000, "reasoning": 0, "cache": {"read": 100000, "write": 0}}
        }),
    )
    .await;

    // Fetch 30-day summary.
    let res: Value = http
        .get(format!("{}/v1/usage?days=30", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(res["days"], 30);
    assert_eq!(res["resolution"], "day");
    assert_eq!(res["totals"]["runs"], 3);
    assert_eq!(res["totals"]["threads"], 3);
    assert_eq!(res["series"].as_array().unwrap().len(), 30);

    // Codex uncached input = 100_000 - 80_000 = 20_000; gpt-5.4 cost = 0.02*2.5 + 0.08*0.25 + 0.01*10 = 0.17 USD.
    let models = res["models"].as_array().unwrap();
    assert_eq!(models.len(), 4);
    let gpt = models.iter().find(|m| m["model"] == "gpt-5.4").unwrap();
    assert_eq!(gpt["input_tokens"], 20000);
    assert_eq!(gpt["cache_read_tokens"], 80000);
    assert!((gpt["cost_usd"].as_f64().unwrap() - 0.17).abs() < 1e-5);
    assert_eq!(gpt["cost_source"], "model_priced");

    let ollama = models.iter().find(|m| m["model"] == "ollama/qwen3-coder:32b").unwrap();
    assert_eq!(ollama["unpriced"], true);
    assert_eq!(ollama["cost_source"], "unpriced");
    assert_eq!(res["totals"]["unpriced_tokens"], 650000);

    // Set a custom price for the Ollama model and verify recalculation.
    let put = http
        .put(format!("{}/v1/usage/prices", env.base_url))
        .bearer_auth(DEV_KEY)
        .json(&json!({
            "model": "ollama/qwen3-coder:32b",
            "input_per_m": 1.0,
            "output_per_m": 2.0,
            "cache_read_m": 0.1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);

    let after: Value = http
        .get(format!("{}/v1/usage?days=30", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ollama_after = after["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model"] == "ollama/qwen3-coder:32b")
        .unwrap();
    assert_eq!(ollama_after["unpriced"], false);
    assert_eq!(ollama_after["cost_source"], "override");
    // 0.5M * 1.0 + 0.1M * 0.1 + 0.05M * 2.0 = 0.61 USD
    assert!((ollama_after["cost_usd"].as_f64().unwrap() - 0.61).abs() < 1e-5);
    assert_eq!(after["totals"]["unpriced_tokens"], 0);

    // Filter by repo=acme/api should return only the Codex run, while keeping both repos in filter options.
    let filtered: Value = http
        .get(format!("{}/v1/usage?days=30&repo=acme/api", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(filtered["totals"]["runs"], 1);
    assert_eq!(filtered["models"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["filters"]["repos"].as_array().unwrap().len(), 2);

    // Delete override -> back to unpriced.
    let del = http
        .delete(format!("{}/v1/usage/prices?model=ollama%2Fqwen3-coder%3A32b", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::NO_CONTENT);

    let reset: Value = http
        .get(format!("{}/v1/usage?days=30", env.base_url))
        .bearer_auth(DEV_KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reset["totals"]["unpriced_tokens"], 650000);
}
