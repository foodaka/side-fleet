//! Normalized per-model token and cost extraction from any agent's `result` JSON.
//!
//! Each agent reports usage slightly differently:
//! * Claude Code: `model_usage` (per-model map, including subagents) or legacy `usage` + `total_cost_usd`.
//! * Codex: `usage.input` INCLUDES `usage.cache_read` (OpenAI convention), so uncached input is `input - cache_read`.
//! * OpenCode: `usage.input` (uncached), `usage.cache.{read,write}`, `usage.output`, `usage.reasoning`, `total_cost_usd`.
//! * Antigravity: `usage.{input,output,reasoning,cache_read}` (no provider-reported cost).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Agent;

/// Normalized usage for one model inside a single run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelUsageEntry {
    pub model: String,
    /// Uncached input tokens (excludes `cache_read` and `cache_write`).
    pub input: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub output: i64,
    /// Reasoning / thinking tokens (included in `output` for billing display).
    pub reasoning: i64,
    /// Provider-reported cost in USD when > 0, else `None` (priced via rate catalog).
    pub cost_usd: Option<f64>,
}

impl ModelUsageEntry {
    pub fn total_tokens(&self) -> i64 {
        self.input + self.cache_read + self.cache_write + self.output
    }

    fn is_empty(&self) -> bool {
        self.input == 0
            && self.cache_read == 0
            && self.cache_write == 0
            && self.output == 0
            && self.reasoning == 0
            && self.cost_usd.is_none_or(|c| c <= 0.0)
    }
}

fn nonneg_i64(v: Option<&Value>) -> i64 {
    v.and_then(|x| x.as_i64().or_else(|| x.as_u64().and_then(|u| i64::try_from(u).ok())).or_else(|| x.as_f64().map(|f| f as i64)))
        .map(|n| n.max(0))
        .unwrap_or(0)
}

fn positive_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|f| f.is_finite() && *f > 0.0)
}

fn resolve_model(agent: Agent, result: &Value, fallback_model: &str) -> String {
    result
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let f = fallback_model.trim();
            (!f.is_empty()).then_some(f)
        })
        .unwrap_or_else(|| agent.as_str())
        .to_string()
}

fn unwrap_usage_payload(result: &Value) -> &Value {
    let has_direct = result.get("model_usage").is_some_and(|v| !v.is_null())
        || result.get("usage").is_some_and(|v| !v.is_null())
        || result.get("total_cost_usd").is_some_and(|v| !v.is_null());
    if has_direct {
        return result;
    }
    if let Some(partial) = result.get("partial_result").filter(|v| v.is_object()) {
        let partial_direct = partial.get("model_usage").is_some_and(|v| !v.is_null())
            || partial.get("usage").is_some_and(|v| !v.is_null())
            || partial.get("total_cost_usd").is_some_and(|v| !v.is_null());
        if partial_direct {
            return partial;
        }
        if let Some(nested) = partial.get("result").filter(|v| v.is_object()) {
            return nested;
        }
        return partial;
    }
    if let Some(nested) = result.get("result").filter(|v| v.is_object()) {
        return nested;
    }
    result
}

/// Extract zero or more normalized per-model usage entries from a finished run's `result` JSON.
/// Unwraps `partial_result` / nested `result` objects for stopped or failed runs.
pub fn extract_run_usage(agent: Agent, fallback_model: &str, result: &Value) -> Vec<ModelUsageEntry> {
    let result = unwrap_usage_payload(result);
    // Claude Code multi-model breakdown (`model_usage` produced by `stream.rs`).
    if let Some(mu) = result.get("model_usage").and_then(Value::as_object) {
        let mut entries = Vec::new();
        for (model, v) in mu {
            let Some(obj) = v.as_object() else { continue };
            let entry = ModelUsageEntry {
                model: model.trim().to_string(),
                input: nonneg_i64(obj.get("input")),
                cache_read: nonneg_i64(obj.get("cache_read")),
                cache_write: nonneg_i64(obj.get("cache_write")),
                output: nonneg_i64(obj.get("output")),
                reasoning: nonneg_i64(obj.get("reasoning")),
                cost_usd: positive_f64(obj.get("cost_usd")),
            };
            if !entry.model.is_empty() && !entry.is_empty() {
                entries.push(entry);
            }
        }
        if !entries.is_empty() {
            // If Claude reported total_cost_usd on the run but omitted per-model costUSD on a
            // single-model run, attach total_cost_usd to that single entry.
            if entries.len() == 1 && entries[0].cost_usd.is_none() {
                entries[0].cost_usd = positive_f64(result.get("total_cost_usd"));
            }
            return entries;
        }
    }

    let model = resolve_model(agent, result, fallback_model);
    let cost_usd = positive_f64(result.get("total_cost_usd"));
    let u = result.get("usage").and_then(Value::as_object);

    let (input, cache_read, cache_write, output, reasoning) = match (agent, u) {
        (Agent::Codex, Some(u)) => {
            let raw_in = nonneg_i64(u.get("input"));
            let cache_read = nonneg_i64(u.get("cache_read"));
            let cache_write = nonneg_i64(u.get("cache_write"));
            let uncached = raw_in.saturating_sub(cache_read);
            (uncached, cache_read, cache_write, nonneg_i64(u.get("output")), nonneg_i64(u.get("reasoning")))
        }
        (Agent::Opencode, Some(u)) => {
            let cache = u.get("cache").and_then(Value::as_object);
            let cache_read = cache.map(|c| nonneg_i64(c.get("read"))).unwrap_or_else(|| nonneg_i64(u.get("cache_read")));
            let cache_write = cache.map(|c| nonneg_i64(c.get("write"))).unwrap_or_else(|| nonneg_i64(u.get("cache_write")));
            (nonneg_i64(u.get("input")), cache_read, cache_write, nonneg_i64(u.get("output")), nonneg_i64(u.get("reasoning")))
        }
        (_, Some(u)) => (
            nonneg_i64(u.get("input")),
            nonneg_i64(u.get("cache_read")),
            nonneg_i64(u.get("cache_write")),
            nonneg_i64(u.get("output")),
            nonneg_i64(u.get("reasoning")),
        ),
        (_, None) => (0, 0, 0, 0, 0),
    };

    let entry = ModelUsageEntry { model, input, cache_read, cache_write, output, reasoning, cost_usd };
    if entry.is_empty() { vec![] } else { vec![entry] }
}

#[cfg(test)]
mod tests {
    #[test]
    fn extract_run_usage_unwraps_partial_and_nested_results() {
        let stopped = serde_json::json!({
            "reason": "stopped by request",
            "partial_result": {
                "model": "openrouter/anthropic/claude-sonnet-4.5",
                "total_cost_usd": 0.42,
                "usage": { "input": 1200, "output": 300, "cache": { "read": 500, "write": 100 } }
            }
        });
        let entries = extract_run_usage(Agent::Opencode, "openrouter/anthropic/claude-sonnet-4.5", &stopped);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].input, 1200);
        assert_eq!(entries[0].output, 300);
        assert_eq!(entries[0].cache_read, 500);
        assert_eq!(entries[0].cost_usd, Some(0.42));

        let nested = serde_json::json!({
            "error": "budget exceeded",
            "partial_result": {
                "result": {
                    "usage": { "input": 800, "output": 150 },
                    "total_cost_usd": 0.15
                }
            }
        });
        let entries2 = extract_run_usage(Agent::Opencode, "openrouter/openai/gpt-4o", &nested);
        assert_eq!(entries2.len(), 1);
        assert_eq!(entries2[0].input, 800);
        assert_eq!(entries2[0].cost_usd, Some(0.15));
    }

    use super::*;
    use crate::redact::redact_json;
    use crate::stream::{ClaudeStream, MappedLine};
    use serde_json::json;

    #[test]
    fn claude_stream_preserves_usage_and_model_usage_past_redaction() {
        let mut s = ClaudeStream::default();
        let lines = [
            r#"{"type":"system","subtype":"init","model":"claude-opus-4-6","session_id":"s1","tools":[]}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Done.","session_id":"s1","total_cost_usd":0.145,"usage":{"input_tokens":1200,"cache_read_input_tokens":45000,"cache_creation_input_tokens":3000,"output_tokens":600},"modelUsage":{"claude-opus-4-6":{"inputTokens":1000,"outputTokens":500,"cacheReadInputTokens":40000,"cacheCreationInputTokens":3000,"costUSD":0.14,"contextWindow":1000000},"claude-haiku-4-5":{"inputTokens":200,"outputTokens":100,"cacheReadInputTokens":5000,"cacheCreationInputTokens":0,"costUSD":0.005,"contextWindow":200000}}}"#,
        ];
        let mut result_payload = Value::Null;
        for l in lines {
            if let MappedLine::Events(evs) = s.map_line(l) {
                for e in evs {
                    if e.kind == "result" {
                        result_payload = e.payload;
                    }
                }
            }
        }
        let redacted = redact_json(&result_payload);
        assert_eq!(redacted["usage"], result_payload["usage"]);
        assert_eq!(redacted["model_usage"], result_payload["model_usage"]);
        assert_eq!(redacted["model"], "claude-opus-4-6");

        let mut entries = extract_run_usage(Agent::Claude, "opus", &redacted);
        entries.sort_by(|a, b| a.model.cmp(&b.model));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].model, "claude-haiku-4-5");
        assert_eq!(entries[0].cost_usd, Some(0.005));
        assert_eq!(entries[1].model, "claude-opus-4-6");
        assert_eq!(entries[1].input, 1000);
        assert_eq!(entries[1].cache_read, 40000);
        assert_eq!(entries[1].cache_write, 3000);
        assert_eq!(entries[1].output, 500);
        assert_eq!(entries[1].cost_usd, Some(0.14));
    }

    #[test]
    fn codex_subtracts_cached_from_input() {
        let r = json!({
            "model": "gpt-5.4",
            "total_cost_usd": null,
            "usage": {"input": 59711, "cache_read": 51712, "cache_write": 0, "output": 223, "reasoning": 40}
        });
        let entries = extract_run_usage(Agent::Codex, "", &r);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].model, "gpt-5.4");
        assert_eq!(entries[0].input, 59711 - 51712);
        assert_eq!(entries[0].cache_read, 51712);
        assert_eq!(entries[0].output, 223);
        assert_eq!(entries[0].reasoning, 40);
        assert_eq!(entries[0].cost_usd, None);
    }

    #[test]
    fn opencode_reads_nested_cache_and_cost() {
        let r = json!({
            "total_cost_usd": 0.0153,
            "usage": {"input": 27000, "output": 700, "reasoning": 20, "cache": {"read": 20000, "write": 100}}
        });
        let entries = extract_run_usage(Agent::Opencode, "deepseek/deepseek-r1", &r);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].model, "deepseek/deepseek-r1");
        assert_eq!(entries[0].input, 27000);
        assert_eq!(entries[0].cache_read, 20000);
        assert_eq!(entries[0].cache_write, 100);
        assert_eq!(entries[0].cost_usd, Some(0.0153));
    }

    #[test]
    fn legacy_claude_cost_only_run_is_preserved() {
        let r = json!({"total_cost_usd": 0.42});
        let entries = extract_run_usage(Agent::Claude, "sonnet", &r);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].model, "sonnet");
        assert_eq!(entries[0].cost_usd, Some(0.42));
        assert_eq!(entries[0].total_tokens(), 0);
    }

    #[test]
    fn null_top_level_usage_falls_back_to_partial_result() {
        let r = json!({
            "usage": null,
            "total_cost_usd": null,
            "partial_result": {
                "total_cost_usd": 0.0321,
                "usage": { "input": 12000, "output": 500, "cache": { "read": 4000, "write": 200 } }
            }
        });
        let entries = extract_run_usage(Agent::Opencode, "openrouter/anthropic/claude-sonnet-4.5", &r);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].input, 12000);
        assert_eq!(entries[0].output, 500);
        assert_eq!(entries[0].cache_read, 4000);
        assert_eq!(entries[0].cache_write, 200);
        assert_eq!(entries[0].cost_usd, Some(0.0321));
    }
}
