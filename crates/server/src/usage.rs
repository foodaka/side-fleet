//! Model usage analytics, API-equivalent pricing, and per-org custom price overrides.
//!
//! Finished runs write normalized per-model rows into `run_usage` inside `db::finish_run`.
//! `GET /v1/usage` aggregates those rows for the caller's org over 24h / 7d / 30d / 90d,
//! pricing models that don't report USD via a built-in + LiteLLM rate card and any
//! per-org overrides from `usage_price_overrides`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Duration as ChronoDuration, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sidefleet_core::{extract_run_usage, Capabilities, Run};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::auth::Caller;
use crate::AppState;

const LITELLM_RATES_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
const LITELLM_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const LITELLM_RETRY_BACKOFF: Duration = Duration::from_secs(15 * 60);
const WORKER_ONLINE_SECS: i64 = 45;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "usage database error");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "database error".into())
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/usage", get(get_usage))
        .route("/v1/usage/prices", axum::routing::put(put_price).delete(delete_price))
}

/// USD per 1M tokens for one model.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelRate {
    pub input_per_m: f64,
    pub output_per_m: f64,
    pub cache_read_m: f64,
    pub cache_write_m: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedRate {
    pub input_per_m: f64,
    pub output_per_m: f64,
    pub cache_read_m: f64,
    pub cache_write_m: f64,
    pub is_override: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceOverride {
    pub model: String,
    pub input_per_m: f64,
    pub output_per_m: f64,
    pub cache_read_m: Option<f64>,
    pub cache_write_m: Option<f64>,
}

struct CachedCatalog {
    litellm: HashMap<String, ModelRate>,
    last_attempt: Option<Instant>,
    last_success: Option<Instant>,
    fetching: bool,
}

/// Shared pricing catalog: curated built-ins + lazily refreshed LiteLLM rates.
#[derive(Clone)]
pub struct PricingCatalog {
    inner: Arc<RwLock<CachedCatalog>>,
}

impl Default for PricingCatalog {
    fn default() -> Self {
        Self {
            inner: Arc::new(RwLock::new(CachedCatalog {
                litellm: HashMap::new(),
                last_attempt: None,
                last_success: None,
                fetching: false,
            })),
        }
    }
}

impl PricingCatalog {
    /// Kick off a non-blocking LiteLLM refresh when stale (disabled in tests or by env var).
    pub fn maybe_refresh(&self) {
        if cfg!(test) || std::env::var("SIDEFLEET_DISABLE_PRICING_FETCH").is_ok_and(|v| v == "1" || v == "true") {
            return;
        }
        let should_fetch = {
            let mut g = match self.inner.write() {
                Ok(g) => g,
                Err(_) => return,
            };
            if g.fetching {
                false
            } else {
                let fresh = g.last_success.is_some_and(|t| t.elapsed() < LITELLM_TTL);
                let cooling = g.last_attempt.is_some_and(|t| t.elapsed() < LITELLM_RETRY_BACKOFF);
                if fresh || cooling {
                    false
                } else {
                    g.fetching = true;
                    g.last_attempt = Some(Instant::now());
                    true
                }
            }
        };
        if !should_fetch {
            return;
        }
        let inner = self.inner.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let fetched = fetch_litellm_rates().await;
                if let Ok(mut g) = inner.write() {
                    g.fetching = false;
                    match fetched {
                        Ok(rates) => {
                            g.litellm = rates;
                            g.last_success = Some(Instant::now());
                        }
                        Err(e) => {
                            tracing::debug!(error = %e, "LiteLLM pricing fetch skipped; using built-in rates");
                        }
                    }
                }
            });
        }
    }

    pub fn lookup(&self, model: &str, overrides: &HashMap<String, ModelRate>) -> Option<ResolvedRate> {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(r) = overrides.get(trimmed) {
            return Some(ResolvedRate {
                input_per_m: r.input_per_m,
                output_per_m: r.output_per_m,
                cache_read_m: r.cache_read_m,
                cache_write_m: r.cache_write_m,
                is_override: true,
            });
        }
        let litellm = self.inner.read().ok();
        for cand in model_lookup_candidates(trimmed) {
            if let Some(g) = &litellm {
                if let Some(r) = g.litellm.get(&cand) {
                    return Some(ResolvedRate {
                        input_per_m: r.input_per_m,
                        output_per_m: r.output_per_m,
                        cache_read_m: r.cache_read_m,
                        cache_write_m: r.cache_write_m,
                        is_override: false,
                    });
                }
            }
            if let Some(r) = builtin_rate(&cand) {
                return Some(ResolvedRate {
                    input_per_m: r.input_per_m,
                    output_per_m: r.output_per_m,
                    cache_read_m: r.cache_read_m,
                    cache_write_m: r.cache_write_m,
                    is_override: false,
                });
            }
        }
        None
    }
}

async fn fetch_litellm_rates() -> anyhow::Result<HashMap<String, ModelRate>> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(8)).build()?;
    let body: Value = client.get(LITELLM_RATES_URL).send().await?.error_for_status()?.json().await?;
    let mut map = HashMap::new();
    let Some(obj) = body.as_object() else { return Ok(map) };
    for (name, v) in obj {
        let Some(entry) = v.as_object() else { continue };
        let Some(inp) = entry.get("input_cost_per_token").and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0) else {
            continue;
        };
        let Some(out) = entry.get("output_cost_per_token").and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0) else {
            continue;
        };
        let cr = entry
            .get("cache_read_input_token_cost")
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite() && *x >= 0.0)
            .unwrap_or(inp);
        let cw = entry
            .get("cache_creation_input_token_cost")
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite() && *x >= 0.0)
            .unwrap_or(inp);
        map.insert(
            name.to_lowercase(),
            ModelRate {
                input_per_m: inp * 1_000_000.0,
                output_per_m: out * 1_000_000.0,
                cache_read_m: cr * 1_000_000.0,
                cache_write_m: cw * 1_000_000.0,
            },
        );
    }
    Ok(map)
}

/// Candidate keys to try in descending specificity (exact, lowercased, stripped provider prefix,
/// stripped Antigravity effort suffix, stripped date suffix).
fn model_lookup_candidates(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    let lower = raw.trim().to_lowercase();
    push(lower.clone());

    // Local models (ollama/...) should never accidentally match cloud models.
    if lower.starts_with("ollama/") {
        return out;
    }

    // Strip known provider prefixes (`anthropic/claude-...`, `openrouter/anthropic/...`).
    let mut stripped = lower.as_str();
    for prefix in ["openrouter/", "anthropic/", "openai/", "google/", "gemini/", "deepseek/", "xai/"] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            stripped = rest;
            push(stripped.to_string());
        }
    }

    // Strip Antigravity reasoning effort suffixes (`gemini-3.1-pro-high` -> `gemini-3.1-pro`).
    for suffix in ["-minimal", "-low", "-medium", "-high", "-xhigh", "-max"] {
        if let Some(base) = stripped.strip_suffix(suffix) {
            push(base.to_string());
        }
    }

    // Strip 8-digit release dates (`claude-sonnet-4-5-20250929` -> `claude-sonnet-4-5`).
    if stripped.len() > 9 {
        let (head, tail) = stripped.split_at(stripped.len() - 9);
        if tail.starts_with('-') && tail[1..].chars().all(|c| c.is_ascii_digit()) {
            push(head.to_string());
        }
    }
    out
}

/// Curated fallback rate card ($ per 1M tokens) so pricing works offline and in tests.
fn builtin_rate(model: &str) -> Option<ModelRate> {
    const fn r(i: f64, o: f64, cr: f64, cw: f64) -> ModelRate {
        ModelRate { input_per_m: i, output_per_m: o, cache_read_m: cr, cache_write_m: cw }
    }
    Some(match model {
        // Anthropic Claude
        "opus" | "claude-opus-4-6" | "claude-opus-4-5" | "claude-opus-4-1" | "claude-opus-4" => r(15.0, 75.0, 1.50, 18.75),
        "sonnet" | "claude-sonnet-4-6" | "claude-sonnet-4-5" | "claude-sonnet-4" | "claude-3-7-sonnet" | "claude-3-5-sonnet" => r(3.0, 15.0, 0.30, 3.75),
        "haiku" | "claude-haiku-4-5" | "claude-3-5-haiku" => r(0.80, 4.0, 0.08, 1.00),

        // OpenAI / Codex
        "gpt-5.4" | "gpt-5.3" | "gpt-5.2" | "gpt-5.1" | "gpt-5" => r(2.50, 10.0, 0.25, 2.50),
        "gpt-5.3-codex" | "gpt-5.2-codex" | "gpt-5.1-codex" | "gpt-5-codex" | "codex-mini-latest" => r(1.50, 6.0, 0.15, 1.50),
        "gpt-5-mini" | "gpt-4.1-mini" => r(0.40, 1.60, 0.10, 0.40),
        "gpt-5-nano" | "gpt-4.1-nano" => r(0.10, 0.40, 0.025, 0.10),
        "gpt-4.1" | "gpt-4o" => r(2.00, 8.0, 0.50, 2.00),
        "o3" => r(2.00, 8.0, 0.50, 2.00),
        "o4-mini" | "o3-mini" => r(1.10, 4.40, 0.275, 1.10),

        // Google Gemini / Antigravity
        "gemini-3.1-pro" | "gemini-3-pro" | "gemini-2.5-pro" | "gemini-4-neon" => r(2.00, 12.0, 0.20, 2.00),
        "gemini-3-flash" | "gemini-2.5-flash" => r(0.30, 1.20, 0.03, 0.30),
        "gemini-2.5-flash-lite" => r(0.10, 0.40, 0.01, 0.10),

        // DeepSeek / Qwen / OpenCode common API models
        "deepseek-r1" | "deepseek-reasoner" => r(0.55, 2.19, 0.14, 0.55),
        "deepseek-v3" | "deepseek-chat" => r(0.27, 1.10, 0.07, 0.27),
        "kimi-k2" | "moonshotai/kimi-k2" => r(0.60, 2.50, 0.15, 0.60),
        _ => return None,
    })
}

/// Record normalized usage rows for a finished run inside its `finish_run` transaction.
pub async fn record_run_usage(
    tx: &mut Transaction<'_, Postgres>,
    org_id: Uuid,
    run: &Run,
    result: Option<&Value>,
) -> sqlx::Result<()> {
    let Some(result) = result else { return Ok(()) };
    let entries = extract_run_usage(run.agent, &run.model, result);
    if entries.is_empty() {
        return Ok(());
    }
    let thread_id = run.parent_id.unwrap_or(run.id);
    let has_openrouter_billed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM run_usage WHERE run_id = $1 AND cost_source = 'openrouter_key')",
    )
    .bind(run.id)
    .fetch_one(&mut **tx)
    .await?;
    for entry in entries {
        let effective_cost = if has_openrouter_billed { Some(0.0) } else { entry.cost_usd };
        sqlx::query(
            "INSERT INTO run_usage (
                org_id, run_id, thread_id, agent, model, worker_id, repo, created_by,
                input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens,
                cost_usd, recorded_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, now())
             ON CONFLICT (run_id, model) DO UPDATE SET
                input_tokens = EXCLUDED.input_tokens,
                cache_read_tokens = EXCLUDED.cache_read_tokens,
                cache_write_tokens = EXCLUDED.cache_write_tokens,
                output_tokens = EXCLUDED.output_tokens,
                reasoning_tokens = EXCLUDED.reasoning_tokens,
                cost_usd = CASE
                    WHEN run_usage.cost_source = 'openrouter_key' THEN run_usage.cost_usd
                    ELSE EXCLUDED.cost_usd
                END,
                recorded_at = EXCLUDED.recorded_at",
        )
        .bind(org_id)
        .bind(run.id)
        .bind(thread_id)
        .bind(run.agent.as_str())
        .bind(&entry.model)
        .bind(&run.worker_id)
        .bind(&run.repo)
        .bind(run.created_by)
        .bind(entry.input)
        .bind(entry.cache_read)
        .bind(entry.cache_write)
        .bind(entry.output)
        .bind(entry.reasoning)
        .bind(effective_cost)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct UsageQuery {
    #[serde(default = "default_days")]
    days: i64,
    /// Comma-separated filter values (e.g. `machine=box1,box2`).
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    repo: Option<String>,
}

fn default_days() -> i64 {
    30
}

fn parse_csv(v: Option<&str>) -> Option<HashSet<String>> {
    let raw = v?.trim();
    if raw.is_empty() {
        return None;
    }
    let set: HashSet<String> = raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
    (!set.is_empty()).then_some(set)
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct CategoryCost {
    pub input: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub output: f64,
    pub unsplit: f64,
}

#[derive(Debug, Serialize)]
pub struct UsageTotals {
    pub cost_usd: f64,
    pub tokens: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub cache_savings_usd: f64,
    pub runs: i64,
    pub threads: i64,
    pub unpriced_tokens: i64,
    pub category_cost: CategoryCost,
}

#[derive(Debug, Serialize)]
pub struct AgentUsageRow {
    pub agent: String,
    pub cost_usd: f64,
    pub tokens: i64,
    pub runs: i64,
    pub threads: i64,
    pub cost_share: f64,
    pub token_share: f64,
}

#[derive(Debug, Serialize)]
pub struct ModelUsageRow {
    pub agent: String,
    pub model: String,
    pub cost_usd: f64,
    pub tokens: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub cache_savings_usd: f64,
    pub runs: i64,
    pub unpriced: bool,
    pub cost_source: &'static str,
    pub cost_share: f64,
    pub token_share: f64,
    pub category_cost: CategoryCost,
    pub rate: Option<ResolvedRate>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct AgentBucket {
    pub cost_usd: f64,
    pub tokens: i64,
}

#[derive(Debug, Serialize)]
pub struct SeriesPoint {
    pub bucket: String,
    pub cost_usd: f64,
    pub tokens: i64,
    pub by_agent: BTreeMap<String, AgentBucket>,
}

#[derive(Debug, Serialize)]
pub struct ModelSeriesPoint {
    pub bucket: String,
    pub cost_usd: f64,
    pub tokens: i64,
}

#[derive(Debug, Serialize)]
pub struct RepoUsageRow {
    pub repo: String,
    pub cost_usd: f64,
    pub tokens: i64,
    pub runs: i64,
    pub models: usize,
}

#[derive(Debug, Serialize)]
pub struct MachineUsageRow {
    pub worker_id: String,
    pub display_name: String,
    pub online: bool,
    pub cost_usd: f64,
    pub tokens: i64,
    pub runs: i64,
    pub agents: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct UsageFilterOptions {
    pub machines: Vec<MachineFilterOption>,
    pub agents: Vec<String>,
    pub repos: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct MachineFilterOption {
    pub worker_id: String,
    pub display_name: String,
    pub online: bool,
}

#[derive(Debug, Serialize)]
pub struct FleetLimitRow {
    pub worker_id: String,
    pub display_name: String,
    pub online: bool,
    pub agent: String,
    pub limited_until: Option<DateTime<Utc>>,
    pub signed_out: bool,
}

#[derive(Debug, Serialize)]
pub struct UsageResponse {
    pub days: i64,
    pub resolution: &'static str,
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub totals: UsageTotals,
    pub agents: Vec<AgentUsageRow>,
    pub models: Vec<ModelUsageRow>,
    pub series: Vec<SeriesPoint>,
    pub model_series: BTreeMap<String, Vec<ModelSeriesPoint>>,
    pub repos: Vec<RepoUsageRow>,
    pub machines: Vec<MachineUsageRow>,
    pub filters: UsageFilterOptions,
    pub limits: Vec<FleetLimitRow>,
    pub price_overrides: Vec<PriceOverride>,
}

struct UsageDbRow {
    run_id: Uuid,
    thread_id: Uuid,
    agent: String,
    model: String,
    worker_id: Option<String>,
    repo: String,
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    output_tokens: i64,
    reasoning_tokens: i64,
    cost_usd: Option<f64>,
    cost_source: String,
    recorded_at: DateTime<Utc>,
}

fn bucket_key(ts: DateTime<Utc>, hourly: bool) -> String {
    if hourly {
        ts.with_minute(0)
            .and_then(|t| t.with_second(0))
            .and_then(|t| t.with_nanosecond(0))
            .unwrap_or(ts)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    } else {
        ts.format("%Y-%m-%d").to_string()
    }
}

fn enumerate_buckets(now: DateTime<Utc>, days: i64) -> (DateTime<Utc>, Vec<String>) {
    if days == 1 {
        let end_hour = now
            .with_minute(0)
            .and_then(|t| t.with_second(0))
            .and_then(|t| t.with_nanosecond(0))
            .unwrap_or(now);
        let since = end_hour - ChronoDuration::hours(23);
        let keys = (0..24)
            .map(|h| (since + ChronoDuration::hours(h)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .collect();
        (since, keys)
    } else {
        let today = now.date_naive();
        let start_date = today - ChronoDuration::days(days - 1);
        let since = start_date.and_hms_opt(0, 0, 0).expect("valid midnight").and_utc();
        let keys = (0..days)
            .map(|d| (start_date + ChronoDuration::days(d)).format("%Y-%m-%d").to_string())
            .collect();
        (since, keys)
    }
}

async fn get_usage(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<UsageQuery>,
) -> Result<Json<UsageResponse>, ApiError> {
    state.usage_rates.maybe_refresh();
    let org = caller.org_id();
    let days = match q.days {
        1 | 7 | 30 | 90 => q.days,
        d if d <= 1 => 1,
        d if d <= 7 => 7,
        d if d <= 30 => 30,
        _ => 90,
    };
    let hourly = days == 1;
    let now = Utc::now();
    let (since, bucket_keys) = enumerate_buckets(now, days);
    let machine_filter = parse_csv(q.machine.as_deref());
    let agent_filter = parse_csv(q.agent.as_deref());
    let repo_filter = parse_csv(q.repo.as_deref());

    // Load org custom price overrides.
    let override_rows = sqlx::query(
        "SELECT model, input_per_m, output_per_m, cache_read_m, cache_write_m
           FROM usage_price_overrides
          WHERE org_id = $1
          ORDER BY model",
    )
    .bind(org)
    .fetch_all(&state.pool)
    .await?;

    let mut overrides_map = HashMap::new();
    let mut price_overrides = Vec::with_capacity(override_rows.len());
    for row in override_rows {
        let model: String = row.get("model");
        let input_per_m: f64 = row.get("input_per_m");
        let output_per_m: f64 = row.get("output_per_m");
        let cache_read_m: Option<f64> = row.get("cache_read_m");
        let cache_write_m: Option<f64> = row.get("cache_write_m");
        overrides_map.insert(
            model.clone(),
            ModelRate {
                input_per_m,
                output_per_m,
                cache_read_m: cache_read_m.unwrap_or(input_per_m * 0.1),
                cache_write_m: cache_write_m.unwrap_or(input_per_m * 1.25),
            },
        );
        price_overrides.push(PriceOverride { model, input_per_m, output_per_m, cache_read_m, cache_write_m });
    }

    // Load workers and active rate limits for machine names, online status, and the Limits tab.
    let worker_rows = sqlx::query(
        "SELECT id, display_name, capabilities, last_heartbeat_at
           FROM workers
          WHERE org_id = $1
          ORDER BY display_name, id",
    )
    .bind(org)
    .fetch_all(&state.pool)
    .await?;

    let mut worker_meta: HashMap<String, (String, bool, Capabilities)> = HashMap::new();
    for r in worker_rows {
        let id: String = r.get("id");
        let display_name: String = r.get("display_name");
        let caps: Capabilities = serde_json::from_value(r.get::<Value, _>("capabilities")).unwrap_or_default();
        let hb: DateTime<Utc> = r.get("last_heartbeat_at");
        let online = (now - hb).num_seconds() <= WORKER_ONLINE_SECS;
        worker_meta.insert(id, (display_name, online, caps));
    }

    let active_limits = crate::db::active_limits(&state.pool, org).await?;
    let mut limits = Vec::new();
    let mut sorted_workers: Vec<_> = worker_meta.iter().collect();
    sorted_workers.sort_by(|a, b| a.1 .0.cmp(&b.1 .0).then_with(|| a.0.cmp(b.0)));
    for (wid, (display_name, online, caps)) in sorted_workers {
        for agent in caps.agents.runnable() {
            let until = active_limits
                .get(wid)
                .and_then(|m| m.get(agent.as_str()))
                .and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc));
            limits.push(FleetLimitRow {
                worker_id: wid.clone(),
                display_name: display_name.clone(),
                online: *online,
                agent: agent.as_str().into(),
                limited_until: until,
                signed_out: caps.is_signed_out(agent),
            });
        }
    }

    // Load usage rows in window for this org.
    let rows = sqlx::query(
        "SELECT run_id, thread_id, agent, model, worker_id, repo,
                input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens,
                cost_usd, cost_source, recorded_at
           FROM run_usage
          WHERE org_id = $1 AND recorded_at >= $2
          ORDER BY recorded_at ASC",
    )
    .bind(org)
    .bind(since)
    .fetch_all(&state.pool)
    .await?;

    let db_rows: Vec<UsageDbRow> = rows
        .into_iter()
        .map(|r| UsageDbRow {
            run_id: r.get("run_id"),
            thread_id: r.get("thread_id"),
            agent: r.get("agent"),
            model: r.get("model"),
            worker_id: r.get("worker_id"),
            repo: r.get("repo"),
            input_tokens: r.get("input_tokens"),
            cache_read_tokens: r.get("cache_read_tokens"),
            cache_write_tokens: r.get("cache_write_tokens"),
            output_tokens: r.get("output_tokens"),
            reasoning_tokens: r.get("reasoning_tokens"),
            cost_usd: r.get("cost_usd"),
            cost_source: r.get("cost_source"),
            recorded_at: r.get("recorded_at"),
        })
        .collect();

    // Collect unfiltered dropdown options from the window.
    let mut opt_machines = BTreeSet::new();
    let mut opt_agents = BTreeSet::new();
    let mut opt_repos = BTreeSet::new();
    for r in &db_rows {
        if let Some(w) = &r.worker_id {
            if !w.is_empty() {
                opt_machines.insert(w.clone());
            }
        }
        opt_agents.insert(r.agent.clone());
        if !r.repo.is_empty() {
            opt_repos.insert(r.repo.clone());
        }
    }

    // Aggregate filtered rows.
    let mut total_cost = 0.0;
    let mut total_tokens = 0i64;
    let mut total_input = 0i64;
    let mut total_cache_read = 0i64;
    let mut total_cache_write = 0i64;
    let mut total_output = 0i64;
    let mut total_reasoning = 0i64;
    let mut total_cache_savings = 0.0;
    let mut total_unpriced_tokens = 0i64;
    let mut total_cat = CategoryCost::default();
    let mut distinct_runs: HashSet<Uuid> = HashSet::new();
    let mut distinct_threads: HashSet<Uuid> = HashSet::new();

    struct AgentAcc {
        cost: f64,
        tokens: i64,
        runs: HashSet<Uuid>,
        threads: HashSet<Uuid>,
    }
    let mut by_agent: HashMap<String, AgentAcc> = HashMap::new();

    struct ModelAcc {
        agent: String,
        model: String,
        cost: f64,
        tokens: i64,
        input: i64,
        cache_read: i64,
        cache_write: i64,
        output: i64,
        reasoning: i64,
        cache_savings: f64,
        runs: HashSet<Uuid>,
        priced_rows: usize,
        openrouter_rows: usize,
        provider_rows: usize,
        override_rows: usize,
        total_rows: usize,
        cat: CategoryCost,
        rate: Option<ResolvedRate>,
    }
    let mut by_model: HashMap<(String, String), ModelAcc> = HashMap::new();

    struct RepoAcc {
        cost: f64,
        tokens: i64,
        runs: HashSet<Uuid>,
        models: HashSet<String>,
    }
    let mut by_repo: HashMap<String, RepoAcc> = HashMap::new();

    struct MachineAcc {
        cost: f64,
        tokens: i64,
        runs: HashSet<Uuid>,
        agents: BTreeSet<String>,
    }
    let mut by_machine: HashMap<String, MachineAcc> = HashMap::new();

    let mut series_map: BTreeMap<String, (f64, i64, BTreeMap<String, AgentBucket>)> =
        bucket_keys.iter().map(|k| (k.clone(), (0.0, 0, BTreeMap::new()))).collect();
    let mut model_series_map: BTreeMap<String, BTreeMap<String, (f64, i64)>> = BTreeMap::new();
    // Runs with an authoritative openrouter_key billed row must never be repriced/double-counted
    // on sibling rows (e.g. provider-stripped model_usage rows) even when price overrides exist.
    let openrouter_billed_runs: HashSet<Uuid> = db_rows
        .iter()
        .filter(|r| r.cost_source == "openrouter_key")
        .map(|r| r.run_id)
        .collect();

    for r in &db_rows {
        if let Some(mf) = &machine_filter {
            if !r.worker_id.as_deref().is_some_and(|w| mf.contains(w)) {
                continue;
            }
        }
        if let Some(af) = &agent_filter {
            if !af.contains(&r.agent) {
                continue;
            }
        }
        if let Some(rf) = &repo_filter {
            if !rf.contains(&r.repo) {
                continue;
            }
        }

        let row_tokens = r.input_tokens + r.cache_read_tokens + r.cache_write_tokens + r.output_tokens;
        let rate = state.usage_rates.lookup(&r.model, &overrides_map);

        // Unified cost precedence (identical to benchmarks.rs):
        // 1. cost_source == "openrouter_key" (authoritative billed USD) ALWAYS wins over overrides.
        //    Sibling rows on the same run_id contribute $0 so overrides cannot double-count them.
        // 2. Org custom price override (usage_price_overrides).
        // 3. Provider-reported cost_usd.
        // 4. Built-in / LiteLLM rate table estimate.
        let is_openrouter_key = r.cost_source == "openrouter_key";
        let (row_cost, row_cat, row_savings, is_priced, is_provider, is_override) = if is_openrouter_key {
            let billed = r.cost_usd.unwrap_or(0.0);
            let (cat, sav) = if let Some(rt) = rate.as_ref() {
                let (est, mut cat, sav) = calc_rate_cost(r, rt);
                if est > 0.0 {
                    let k = billed / est;
                    cat.input *= k;
                    cat.cache_read *= k;
                    cat.cache_write *= k;
                    cat.output *= k;
                    (cat, sav)
                } else {
                    (CategoryCost { unsplit: billed, ..Default::default() }, sav)
                }
            } else {
                (CategoryCost { unsplit: billed, ..Default::default() }, 0.0)
            };
            (billed, cat, sav, true, true, false)
        } else if openrouter_billed_runs.contains(&r.run_id) {
            (0.0, CategoryCost::default(), 0.0, true, false, false)
        } else {
            match (rate.as_ref(), r.cost_usd) {
                (Some(rt), _) if rt.is_override => {
                    let (c, cat, sav) = calc_rate_cost(r, rt);
                    (c, cat, sav, true, false, true)
                }
                (Some(rt), Some(reported)) => {
                    let (est, mut cat, sav) = calc_rate_cost(r, rt);
                    if est > 0.0 {
                        // Scale category components proportionally so they sum to the reported USD.
                        let k = reported / est;
                        cat.input *= k;
                        cat.cache_read *= k;
                        cat.cache_write *= k;
                        cat.output *= k;
                    } else {
                        cat.unsplit = reported;
                    }
                    (reported, cat, sav, true, true, false)
                }
                (None, Some(reported)) => {
                    let cat = CategoryCost { unsplit: reported, ..Default::default() };
                    (reported, cat, 0.0, true, true, false)
                }
                (Some(rt), None) => {
                    let (c, cat, sav) = calc_rate_cost(r, rt);
                    (c, cat, sav, true, false, false)
                }
                (None, None) => (0.0, CategoryCost::default(), 0.0, false, false, false),
            }
        };

        total_cost += row_cost;
        total_tokens += row_tokens;
        total_input += r.input_tokens;
        total_cache_read += r.cache_read_tokens;
        total_cache_write += r.cache_write_tokens;
        total_output += r.output_tokens;
        total_reasoning += r.reasoning_tokens;
        total_cache_savings += row_savings;
        if !is_priced {
            total_unpriced_tokens += row_tokens;
        }
        add_cat(&mut total_cat, &row_cat);
        distinct_runs.insert(r.run_id);
        distinct_threads.insert(r.thread_id);

        let ag = by_agent.entry(r.agent.clone()).or_insert_with(|| AgentAcc {
            cost: 0.0,
            tokens: 0,
            runs: HashSet::new(),
            threads: HashSet::new(),
        });
        ag.cost += row_cost;
        ag.tokens += row_tokens;
        ag.runs.insert(r.run_id);
        ag.threads.insert(r.thread_id);

        let m_acc = by_model.entry((r.agent.clone(), r.model.clone())).or_insert_with(|| ModelAcc {
            agent: r.agent.clone(),
            model: r.model.clone(),
            cost: 0.0,
            tokens: 0,
            input: 0,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            reasoning: 0,
            cache_savings: 0.0,
            runs: HashSet::new(),
            priced_rows: 0,
            openrouter_rows: 0,
            provider_rows: 0,
            override_rows: 0,
            total_rows: 0,
            cat: CategoryCost::default(),
            rate: rate.clone(),
        });
        m_acc.cost += row_cost;
        m_acc.tokens += row_tokens;
        m_acc.input += r.input_tokens;
        m_acc.cache_read += r.cache_read_tokens;
        m_acc.cache_write += r.cache_write_tokens;
        m_acc.output += r.output_tokens;
        m_acc.reasoning += r.reasoning_tokens;
        m_acc.cache_savings += row_savings;
        m_acc.runs.insert(r.run_id);
        m_acc.total_rows += 1;
        if is_priced {
            m_acc.priced_rows += 1;
        }
        if is_openrouter_key {
            m_acc.openrouter_rows += 1;
        }
        if is_provider {
            m_acc.provider_rows += 1;
        }
        if is_override {
            m_acc.override_rows += 1;
        }
        add_cat(&mut m_acc.cat, &row_cat);

        if !r.repo.is_empty() {
            let rp = by_repo.entry(r.repo.clone()).or_insert_with(|| RepoAcc {
                cost: 0.0,
                tokens: 0,
                runs: HashSet::new(),
                models: HashSet::new(),
            });
            rp.cost += row_cost;
            rp.tokens += row_tokens;
            rp.runs.insert(r.run_id);
            rp.models.insert(r.model.clone());
        }

        if let Some(wid) = &r.worker_id {
            if !wid.is_empty() {
                let mc = by_machine.entry(wid.clone()).or_insert_with(|| MachineAcc {
                    cost: 0.0,
                    tokens: 0,
                    runs: HashSet::new(),
                    agents: BTreeSet::new(),
                });
                mc.cost += row_cost;
                mc.tokens += row_tokens;
                mc.runs.insert(r.run_id);
                mc.agents.insert(r.agent.clone());
            }
        }

        let bk = bucket_key(r.recorded_at, hourly);
        if let Some(slot) = series_map.get_mut(&bk) {
            slot.0 += row_cost;
            slot.1 += row_tokens;
            let ab = slot.2.entry(r.agent.clone()).or_default();
            ab.cost_usd += row_cost;
            ab.tokens += row_tokens;
        }
        let mkey = format!("{}:{}", r.agent, r.model);
        let ms = model_series_map.entry(mkey).or_default();
        let entry = ms.entry(bk).or_insert((0.0, 0));
        entry.0 += row_cost;
        entry.1 += row_tokens;
    }

    let mut agents: Vec<AgentUsageRow> = by_agent
        .into_iter()
        .map(|(agent, a)| AgentUsageRow {
            agent,
            cost_usd: round6(a.cost),
            tokens: a.tokens,
            runs: a.runs.len() as i64,
            threads: a.threads.len() as i64,
            cost_share: if total_cost > 0.0 { a.cost / total_cost } else { 0.0 },
            token_share: if total_tokens > 0 { a.tokens as f64 / total_tokens as f64 } else { 0.0 },
        })
        .collect();
    agents.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then_with(|| b.tokens.cmp(&a.tokens)));

    let mut models: Vec<ModelUsageRow> = by_model
        .into_values()
        .map(|m| {
            let unpriced = m.total_rows > 0 && m.priced_rows == 0;
            let cost_source = if m.openrouter_rows > 0 && m.openrouter_rows == m.total_rows {
                "openrouter_key"
            } else if unpriced {
                "unpriced"
            } else if m.override_rows > 0 {
                "override"
            } else if m.provider_rows > 0 {
                "provider_reported"
            } else {
                "model_priced"
            };
            ModelUsageRow {
                agent: m.agent,
                model: m.model,
                cost_usd: round6(m.cost),
                tokens: m.tokens,
                input_tokens: m.input,
                cache_read_tokens: m.cache_read,
                cache_write_tokens: m.cache_write,
                output_tokens: m.output,
                reasoning_tokens: m.reasoning,
                cache_savings_usd: round6(m.cache_savings),
                runs: m.runs.len() as i64,
                unpriced,
                cost_source,
                cost_share: if !unpriced && total_cost > 0.0 { m.cost / total_cost } else { 0.0 },
                token_share: if total_tokens > 0 { m.tokens as f64 / total_tokens as f64 } else { 0.0 },
                category_cost: round_cat(m.cat),
                rate: m.rate,
            }
        })
        .collect();
    models.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then_with(|| b.tokens.cmp(&a.tokens)));

    let mut repos: Vec<RepoUsageRow> = by_repo
        .into_iter()
        .map(|(repo, r)| RepoUsageRow {
            repo,
            cost_usd: round6(r.cost),
            tokens: r.tokens,
            runs: r.runs.len() as i64,
            models: r.models.len(),
        })
        .collect();
    repos.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then_with(|| b.tokens.cmp(&a.tokens)));

    let mut machines: Vec<MachineUsageRow> = by_machine
        .into_iter()
        .map(|(worker_id, m)| {
            let (display_name, online) = worker_meta
                .get(&worker_id)
                .map(|(n, o, _)| (n.clone(), *o))
                .unwrap_or_else(|| (worker_id.clone(), false));
            MachineUsageRow {
                worker_id,
                display_name,
                online,
                cost_usd: round6(m.cost),
                tokens: m.tokens,
                runs: m.runs.len() as i64,
                agents: m.agents.into_iter().collect(),
            }
        })
        .collect();
    machines.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then_with(|| b.tokens.cmp(&a.tokens)));

    let series: Vec<SeriesPoint> = series_map
        .into_iter()
        .map(|(bucket, (cost, tokens, mut by_a))| {
            for ab in by_a.values_mut() {
                ab.cost_usd = round6(ab.cost_usd);
            }
            SeriesPoint { bucket, cost_usd: round6(cost), tokens, by_agent: by_a }
        })
        .collect();

    let model_series: BTreeMap<String, Vec<ModelSeriesPoint>> = model_series_map
        .into_iter()
        .map(|(k, map)| {
            let pts = bucket_keys
                .iter()
                .map(|bk| {
                    let (c, t) = map.get(bk).copied().unwrap_or((0.0, 0));
                    ModelSeriesPoint { bucket: bk.clone(), cost_usd: round6(c), tokens: t }
                })
                .collect();
            (k, pts)
        })
        .collect();

    let filter_machines = opt_machines
        .into_iter()
        .map(|wid| {
            let (display_name, online) = worker_meta
                .get(&wid)
                .map(|(n, o, _)| (n.clone(), *o))
                .unwrap_or_else(|| (wid.clone(), false));
            MachineFilterOption { worker_id: wid, display_name, online }
        })
        .collect();

    Ok(Json(UsageResponse {
        days,
        resolution: if hourly { "hour" } else { "day" },
        since,
        until: now,
        totals: UsageTotals {
            cost_usd: round6(total_cost),
            tokens: total_tokens,
            input_tokens: total_input,
            cache_read_tokens: total_cache_read,
            cache_write_tokens: total_cache_write,
            output_tokens: total_output,
            reasoning_tokens: total_reasoning,
            cache_savings_usd: round6(total_cache_savings),
            runs: distinct_runs.len() as i64,
            threads: distinct_threads.len() as i64,
            unpriced_tokens: total_unpriced_tokens,
            category_cost: round_cat(total_cat),
        },
        agents,
        models,
        series,
        model_series,
        repos,
        machines,
        filters: UsageFilterOptions {
            machines: filter_machines,
            agents: opt_agents.into_iter().collect(),
            repos: opt_repos.into_iter().collect(),
        },
        limits,
        price_overrides,
    }))
}

pub(crate) fn calc_token_cost_usd(
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    output_tokens: i64,
    rt: &ResolvedRate,
) -> f64 {
    (input_tokens as f64 / 1_000_000.0) * rt.input_per_m
        + (cache_read_tokens as f64 / 1_000_000.0) * rt.cache_read_m
        + (cache_write_tokens as f64 / 1_000_000.0) * rt.cache_write_m
        + (output_tokens as f64 / 1_000_000.0) * rt.output_per_m
}

fn calc_rate_cost(r: &UsageDbRow, rt: &ResolvedRate) -> (f64, CategoryCost, f64) {
    let input = (r.input_tokens as f64 / 1_000_000.0) * rt.input_per_m;
    let cache_read = (r.cache_read_tokens as f64 / 1_000_000.0) * rt.cache_read_m;
    let cache_write = (r.cache_write_tokens as f64 / 1_000_000.0) * rt.cache_write_m;
    let output = (r.output_tokens as f64 / 1_000_000.0) * rt.output_per_m;
    let savings = ((r.cache_read_tokens as f64 / 1_000_000.0) * (rt.input_per_m - rt.cache_read_m)).max(0.0);
    let total = calc_token_cost_usd(r.input_tokens, r.cache_read_tokens, r.cache_write_tokens, r.output_tokens, rt);
    (total, CategoryCost { input, cache_read, cache_write, output, unsplit: 0.0 }, savings)
}

fn add_cat(dst: &mut CategoryCost, src: &CategoryCost) {
    dst.input += src.input;
    dst.cache_read += src.cache_read;
    dst.cache_write += src.cache_write;
    dst.output += src.output;
    dst.unsplit += src.unsplit;
}

fn round6(v: f64) -> f64 {
    (v * 1_000_000.0).round() / 1_000_000.0
}

fn round_cat(c: CategoryCost) -> CategoryCost {
    CategoryCost {
        input: round6(c.input),
        cache_read: round6(c.cache_read),
        cache_write: round6(c.cache_write),
        output: round6(c.output),
        unsplit: round6(c.unsplit),
    }
}

#[derive(Debug, Deserialize)]
struct PutPriceRequest {
    model: String,
    input_per_m: f64,
    output_per_m: f64,
    #[serde(default)]
    cache_read_m: Option<f64>,
    #[serde(default)]
    cache_write_m: Option<f64>,
}

fn valid_rate(v: f64) -> bool {
    v.is_finite() && (0.0..=100_000.0).contains(&v)
}

async fn put_price(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(req): Json<PutPriceRequest>,
) -> Result<Json<PriceOverride>, ApiError> {
    let model = req.model.trim();
    if model.is_empty() || model.len() > 200 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "model name must be 1..200 characters".into()));
    }
    if !valid_rate(req.input_per_m)
        || !valid_rate(req.output_per_m)
        || req.cache_read_m.is_some_and(|v| !valid_rate(v))
        || req.cache_write_m.is_some_and(|v| !valid_rate(v))
    {
        return Err(ApiError(StatusCode::BAD_REQUEST, "rates must be non-negative finite numbers".into()));
    }
    let org = caller.org_id();
    sqlx::query(
        "INSERT INTO usage_price_overrides (org_id, model, input_per_m, output_per_m, cache_read_m, cache_write_m, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, now())
         ON CONFLICT (org_id, model) DO UPDATE SET
            input_per_m = EXCLUDED.input_per_m,
            output_per_m = EXCLUDED.output_per_m,
            cache_read_m = EXCLUDED.cache_read_m,
            cache_write_m = EXCLUDED.cache_write_m,
            updated_at = now()",
    )
    .bind(org)
    .bind(model)
    .bind(req.input_per_m)
    .bind(req.output_per_m)
    .bind(req.cache_read_m)
    .bind(req.cache_write_m)
    .execute(&state.pool)
    .await?;

    Ok(Json(PriceOverride {
        model: model.to_string(),
        input_per_m: req.input_per_m,
        output_per_m: req.output_per_m,
        cache_read_m: req.cache_read_m,
        cache_write_m: req.cache_write_m,
    }))
}

#[derive(Debug, Deserialize)]
struct DeletePriceQuery {
    #[serde(default)]
    model: Option<String>,
}

async fn delete_price(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<DeletePriceQuery>,
) -> Result<StatusCode, ApiError> {
    let org = caller.org_id();
    if let Some(m) = q.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query("DELETE FROM usage_price_overrides WHERE org_id = $1 AND model = $2")
            .bind(org)
            .bind(m)
            .execute(&state.pool)
            .await?;
    } else {
        sqlx::query("DELETE FROM usage_price_overrides WHERE org_id = $1")
            .bind(org)
            .execute(&state.pool)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pricing_candidates_strip_prefixes_effort_and_dates() {
        let cat = PricingCatalog::default();
        let empty = HashMap::new();
        assert!(cat.lookup("claude-opus-4-6", &empty).is_some());
        assert!(cat.lookup("anthropic/claude-sonnet-4-5-20250929", &empty).is_some());
        assert!(cat.lookup("gemini-3.1-pro-high", &empty).is_some());
        assert!(cat.lookup("gpt-5.4", &empty).is_some());
        assert!(cat.lookup("ollama/qwen3-coder:32b", &empty).is_none());

        let mut ov = HashMap::new();
        ov.insert(
            "ollama/qwen3-coder:32b".into(),
            ModelRate { input_per_m: 0.2, output_per_m: 0.6, cache_read_m: 0.05, cache_write_m: 0.2 },
        );
        let r = cat.lookup("ollama/qwen3-coder:32b", &ov).unwrap();
        assert!(r.is_override);
        assert_eq!(r.input_per_m, 0.2);
    }
}
