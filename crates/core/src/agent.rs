//! The coding agents a task can run with. Each agent is a CLI on the worker
//! machine with its own sign-in, flags and output format; the worker spawns it
//! and maps its stdout to the same run events (see [`AgentStream`]).

use crate::stream::{usage_limit_in, ClaudeStream, MappedLine};
use crate::{stream_antigravity, stream_codex, stream_opencode, NewEvent, UsageLimit};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    /// Anthropic's Claude Code (`claude -p`), using the machine's Claude sign-in.
    Claude,
    /// OpenAI's Codex CLI (`codex exec`), using the machine's ChatGPT sign-in or API key.
    Codex,
    /// opencode (`opencode run`): open source, any provider it is configured for
    /// (OpenRouter, Ollama, Anthropic, OpenAI, ...).
    Opencode,
    /// Google's Antigravity CLI (`agy -p`), using the machine's Google sign-in: a Google AI
    /// Pro or Ultra plan (Gemini 4 Neon and the rest), a Gemini API key or Gemini Enterprise.
    Antigravity,
}

pub const AGENTS: &[Agent] = &[Agent::Claude, Agent::Codex, Agent::Opencode, Agent::Antigravity];

/// Claude Code's model aliases: each runs the latest version of that model the
/// machine's Claude Code knows, so a new version needs no Sidefleet change.
pub const CLAUDE_MODELS: &[&str] = &["sonnet", "opus", "fable", "haiku"];

/// A full Claude model id (`claude-sonnet-5-5`), as tasks from before the aliases stored.
fn is_claude_model_id(model: &str) -> bool {
    model.len() <= 100
        && model.strip_prefix("claude-").is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// Reasoning efforts Claude Code takes: its `--effort` levels, plus `ultrathink`
/// (the keyword asking for deep thinking on this message) and `ultracode`
/// (xhigh effort plus multi-agent workflow orchestration, also a keyword).
pub const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultrathink", "ultracode"];

/// Codex's `model_reasoning_effort` values.
pub const CODEX_EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh"];

/// What each agent prints when its sign-in is gone (lower case). Kept specific: a task
/// that fails for another reason must not take the machine off the agent.
const AUTH_FAILURES: &[(Agent, &str)] = &[
    (Agent::Claude, "failed to authenticate"),
    (Agent::Claude, "oauth session expired"),
    (Agent::Claude, "oauth token has expired"),
    (Agent::Claude, "invalid api key"),
    (Agent::Claude, "please run /login"),
    (Agent::Claude, "not logged in"),
    (Agent::Claude, "authentication_error"),
    (Agent::Codex, "not logged in"),
    (Agent::Codex, "please log in"),
    (Agent::Codex, "please login"),
    (Agent::Codex, "token_expired"),
    (Agent::Codex, "refresh token"),
    (Agent::Codex, "could not be refreshed"),
    (Agent::Codex, "401 unauthorized"),
    (Agent::Opencode, "invalid api key"),
    (Agent::Opencode, "401 unauthorized"),
    (Agent::Opencode, "no credentials"),
    (Agent::Antigravity, "authentication required"),
    // `agy models` signed out (1.5.25): "Please sign in to view available models."
    (Agent::Antigravity, "please sign in to"),
    (Agent::Antigravity, "gemini_api_key is not set"),
];

/// The line of `text` that says `agent`'s sign-in has expired, if one does.
pub fn auth_failure(agent: Agent, text: &str) -> Option<String> {
    text.lines().map(str::trim).find(|line| {
        let l = line.to_lowercase();
        AUTH_FAILURES.iter().any(|(a, p)| *a == agent && l.contains(p))
    })
    .map(|l| crate::redact(l).chars().take(300).collect())
}

impl Agent {
    /// The command that signs this agent in, as the person would run it.
    pub fn sign_in_command(&self) -> &'static str {
        match self {
            Agent::Claude => "claude auth login",
            Agent::Codex => "codex login",
            Agent::Opencode => "opencode auth login",
            Agent::Antigravity => "agy acp --login",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Opencode => "opencode",
            Agent::Antigravity => "antigravity",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        AGENTS.iter().copied().find(|a| a.as_str() == s)
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Opencode => "opencode",
            Agent::Antigravity => "Antigravity",
        }
    }

    /// Executable looked up on PATH when none is configured.
    pub fn default_bin(&self) -> &'static str {
        match self {
            Agent::Antigravity => "agy",
            other => other.as_str(),
        }
    }

    /// Check a model id for this agent. Claude Code takes one of [`CLAUDE_MODELS`]
    /// or a full `claude-…` id;
    /// Codex, opencode and Antigravity take whatever the machine offers (`gpt-6-luna`,
    /// `openrouter/moonshotai/kimi-k2`, `gemini-4-neon-high`), or empty for the machine's default.
    pub fn check_model(&self, model: &str) -> Result<(), String> {
        match self {
            Agent::Claude if CLAUDE_MODELS.contains(&model) || is_claude_model_id(model) => Ok(()),
            Agent::Claude => Err(format!("model must be one of {} or a full claude-… id", CLAUDE_MODELS.join(", "))),
            Agent::Codex | Agent::Opencode | Agent::Antigravity if model.is_empty() => Ok(()),
            Agent::Codex | Agent::Opencode | Agent::Antigravity => {
                let ok = model.len() <= 200
                    && !model.starts_with('-')
                    && model.chars().all(|c| c.is_ascii_alphanumeric() || "._:/@+-".contains(c));
                if ok {
                    Ok(())
                } else {
                    Err(format!("{model:?} is not a valid {} model id", self.display_name()))
                }
            }
        }
    }
}

impl Agent {
    /// Reasoning efforts this agent takes; empty when it has no such setting (opencode, and
    /// Antigravity, whose model ids carry the effort: `gemini-4-neon-high`).
    pub fn efforts(&self) -> &'static [&'static str] {
        match self {
            Agent::Claude => CLAUDE_EFFORTS,
            Agent::Codex => CODEX_EFFORTS,
            Agent::Opencode | Agent::Antigravity => &[],
        }
    }

    /// Check a reasoning effort for this agent.
    pub fn check_effort(&self, effort: &str) -> Result<(), String> {
        match self.efforts() {
            [] => Err(format!("{} has no reasoning effort setting", self.display_name())),
            all if all.contains(&effort) => Ok(()),
            all => Err(format!("effort must be one of {}", all.join(", "))),
        }
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Maps one agent's stdout, line by line, to run events. Codex and opencode
/// need a little state (the session id, the last message, which tool calls
/// were announced); Claude Code's lines map one to one, apart from the text
/// it streams while it writes (see [`ClaudeStream`]).
///
/// A failed `result` whose text says the account hit its usage limit gets a
/// `usage_limit` field (`{"resets_at": ...}`), which the worker reports when it
/// finishes the run so the control plane can move work to another machine.
pub struct AgentStream {
    inner: Inner,
    /// Claude Code said the account's rate limit rejected the request, resetting at this time.
    rejected: Option<Option<DateTime<Utc>>>,
}

enum Inner {
    Claude(ClaudeStream),
    Codex(stream_codex::CodexStream),
    Opencode(stream_opencode::OpencodeStream),
    Antigravity(stream_antigravity::AntigravityStream),
}

impl AgentStream {
    /// `model` is what the task asked for (reported in `agent_init` when the agent
    /// does not say); `cwd` makes file paths in tool calls relative.
    pub fn new(agent: Agent, model: &str, cwd: &str) -> Self {
        let inner = match agent {
            Agent::Claude => Inner::Claude(ClaudeStream::default()),
            Agent::Codex => Inner::Codex(stream_codex::CodexStream::new(model, cwd)),
            Agent::Opencode => Inner::Opencode(stream_opencode::OpencodeStream::new(model, cwd)),
            Agent::Antigravity => Inner::Antigravity(stream_antigravity::AntigravityStream::new(model, cwd)),
        };
        AgentStream { inner, rejected: None }
    }

    pub fn map_line(&mut self, line: &str) -> MappedLine {
        if matches!(self.inner, Inner::Claude(_)) && line.contains("\"rate_limit_event\"") {
            self.note_rate_limit(line);
        }
        let mut mapped = match &mut self.inner {
            Inner::Claude(s) => s.map_line(line),
            Inner::Codex(s) => s.map_line(line),
            Inner::Opencode(s) => s.map_line(line),
            Inner::Antigravity(s) => s.map_line(line),
        };
        if let MappedLine::Events(evs) = &mut mapped {
            evs.iter_mut().for_each(|e| self.mark_usage_limit(e));
        }
        mapped
    }

    /// Called when stdout closes. Agents that do not print a final result line
    /// (opencode, and Antigravity when it crashes) get one synthesised from what they said.
    pub fn finish(&mut self, exit_ok: bool) -> Vec<NewEvent> {
        let mut evs = match &mut self.inner {
            Inner::Claude(_) | Inner::Codex(_) => vec![],
            Inner::Opencode(s) => s.finish(exit_ok),
            Inner::Antigravity(s) => s.finish(exit_ok),
        };
        evs.iter_mut().for_each(|e| self.mark_usage_limit(e));
        evs
    }

    /// `{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":<unix secs>,...}}`
    fn note_rate_limit(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let Some(info) = v.get("rate_limit_info") else { return };
        if info.get("status").and_then(Value::as_str) == Some("rejected") {
            let resets_at = info.get("resetsAt").and_then(Value::as_i64).and_then(|t| {
                let secs = if t > 100_000_000_000 { t / 1000 } else { t };
                DateTime::from_timestamp(secs, 0)
            });
            self.rejected = Some(resets_at);
        } else {
            self.rejected = None;
        }
    }

    fn mark_usage_limit(&self, ev: &mut NewEvent) {
        if ev.kind != "result" || ev.payload.get("is_error").and_then(Value::as_bool) != Some(true) {
            return;
        }
        let text = ev.payload.get("result").and_then(Value::as_str).unwrap_or("");
        let errors = ev.payload.get("errors").filter(|e| !e.is_null()).map(Value::to_string).unwrap_or_default();
        let limit = match (usage_limit_in(&format!("{text} {errors}")), self.rejected) {
            (Some(l), rejected) => UsageLimit { resets_at: l.resets_at.or(rejected.flatten()) },
            (None, Some(resets_at)) => UsageLimit { resets_at },
            (None, None) => return,
        };
        ev.payload["usage_limit"] = serde_json::to_value(limit).unwrap_or(Value::Null);
    }
}

/// The usage limit a `result` event reports (see [`AgentStream`]), if any.
pub fn result_usage_limit(result: &Value) -> Option<UsageLimit> {
    result.get("usage_limit").and_then(|l| serde_json::from_value(l.clone()).ok())
}

/// A path as the user thinks of it: relative to the task's working directory.
pub(crate) fn relative_path(path: &str, cwd: &str) -> String {
    let cwd = cwd.trim_end_matches('/');
    if !cwd.is_empty() {
        if let Some(rest) = path.strip_prefix(cwd).and_then(|r| r.strip_prefix('/')) {
            return rest.to_string();
        }
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_names_agents() {
        assert_eq!(Agent::parse("codex"), Some(Agent::Codex));
        assert_eq!(Agent::parse("Claude"), None);
        assert_eq!(serde_json::to_string(&Agent::Opencode).unwrap(), "\"opencode\"");
        assert_eq!(Agent::Claude.display_name(), "Claude Code");
        assert_eq!(Agent::parse("antigravity"), Some(Agent::Antigravity));
        assert_eq!(serde_json::to_string(&Agent::Antigravity).unwrap(), "\"antigravity\"");
        assert_eq!(Agent::Antigravity.default_bin(), "agy");
        assert_eq!(Agent::Codex.default_bin(), "codex");
    }

    #[test]
    fn checks_models_per_agent() {
        assert!(Agent::Claude.check_model("sonnet").is_ok());
        assert!(Agent::Claude.check_model("fable").is_ok());
        assert!(Agent::Claude.check_model("claude-sonnet-5-5").is_ok(), "full ids from older tasks still work");
        assert!(Agent::Claude.check_model("claude-").is_err());
        assert!(Agent::Claude.check_model("claude-sonnet; rm -rf").is_err());
        assert!(Agent::Claude.check_model("Sonnet").is_err());
        assert!(Agent::Claude.check_model("gpt-6-luna").is_err());
        assert!(Agent::Claude.check_model("").is_err());
        assert!(Agent::Codex.check_model("").is_ok(), "empty means the machine's default");
        assert!(Agent::Codex.check_model("gpt-6-luna").is_ok());
        assert!(Agent::Opencode.check_model("openrouter/moonshotai/kimi-k2").is_ok());
        assert!(Agent::Opencode.check_model("ollama/qwen3-coder:30b").is_ok());
        assert!(Agent::Opencode.check_model("--dangerously-skip").is_err(), "must not look like a flag");
        assert!(Agent::Codex.check_model("gpt 6; rm -rf").is_err());
        assert!(Agent::Codex.check_model(&"x".repeat(201)).is_err());
        assert!(Agent::Antigravity.check_model("").is_ok());
        assert!(Agent::Antigravity.check_model("gemini-4-neon-high").is_ok());
        assert!(Agent::Antigravity.check_model("-p").is_err());
    }

    #[test]
    fn checks_efforts_per_agent() {
        assert!(Agent::Claude.check_effort("max").is_ok());
        assert!(Agent::Claude.check_effort("ultrathink").is_ok());
        assert!(Agent::Claude.check_effort("minimal").is_err());
        assert!(Agent::Codex.check_effort("minimal").is_ok());
        assert!(Agent::Codex.check_effort("ultracode").is_err());
        assert!(Agent::Opencode.check_effort("high").is_err());
        assert!(Agent::Antigravity.check_effort("high").is_err(), "the model id carries it");
    }

    fn results(agent: Agent, lines: &str, exit_ok: bool) -> Vec<Value> {
        let mut s = AgentStream::new(agent, "", "/tmp/app");
        let mut out = Vec::new();
        for line in lines.lines() {
            if let MappedLine::Events(evs) = s.map_line(line) {
                out.extend(evs);
            }
        }
        out.extend(s.finish(exit_ok));
        out.into_iter().filter(|e| e.kind == "result").map(|e| e.payload).collect()
    }

    #[test]
    fn claude_usage_limit_result_reports_the_reset_time() {
        let r = results(Agent::Claude, include_str!("../tests/fixtures/claude_usage_limit.jsonl"), true);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["is_error"], true);
        let limit = result_usage_limit(&r[0]).expect("usage limit detected");
        assert_eq!(limit.resets_at.unwrap().to_rfc3339(), "2026-10-21T14:00:00+00:00", "from the rate_limit_event");
    }

    #[test]
    fn usage_limits_of_other_agents_and_non_limits() {
        let codex = r#"{"type":"thread.started","thread_id":"t1"}
{"type":"turn.failed","error":{"message":"You've hit your usage limit. Upgrade to Pro or try again in 3 hours."}}"#;
        let r = results(Agent::Codex, codex, false);
        assert_eq!(result_usage_limit(&r[0]), Some(UsageLimit { resets_at: None }));
        let opencode = r#"{"type":"error","timestamp":1,"sessionID":"ses_1","error":{"name":"APIError","data":{"message":"Rate limit exceeded"}}}"#;
        let r = results(Agent::Opencode, opencode, false);
        assert!(result_usage_limit(&r[0]).is_some());
        let antigravity = r#"{"event":"result","result":{"conversation_id":"c1","status":"ERROR","error":"model request failed: RESOURCE_EXHAUSTED: quota exhausted for gemini-4-neon"}}"#;
        let r = results(Agent::Antigravity, antigravity, false);
        assert!(result_usage_limit(&r[0]).is_some());
        // A successful answer that talks about rate limits is not a limit.
        let ok = r#"{"type":"result","subtype":"success","is_error":false,"result":"Added a check for rate limit exceeded errors."}"#;
        assert_eq!(result_usage_limit(&results(Agent::Claude, ok, true)[0]), None);
        // Other failures are not limits either.
        let turns = r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#;
        assert_eq!(result_usage_limit(&results(Agent::Claude, turns, true)[0]), None);
    }

    #[test]
    fn makes_paths_relative_to_the_workspace() {
        assert_eq!(relative_path("/home/u/app/src/a.rs", "/home/u/app"), "src/a.rs");
        assert_eq!(relative_path("/home/u/app/src/a.rs", "/home/u/app/"), "src/a.rs");
        assert_eq!(relative_path("/etc/hosts", "/home/u/app"), "/etc/hosts");
        assert_eq!(relative_path("/home/u/application/x", "/home/u/app"), "/home/u/application/x");
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[test]
    fn expired_sign_ins_are_recognised_per_agent() {
        let claude = "Failed to authenticate: OAuth session expired and could not be refreshed";
        assert_eq!(auth_failure(Agent::Claude, &format!("starting\n{claude}\n")).as_deref(), Some(claude));
        assert!(auth_failure(Agent::Claude, "API Error: 401 {\"type\":\"authentication_error\"}").is_some());
        assert!(auth_failure(Agent::Codex, "Error: Not logged in. Run codex login.").is_some());
        assert!(auth_failure(Agent::Codex, "Your access token could not be refreshed").is_some());
        assert!(auth_failure(Agent::Antigravity, "Error: Authentication required (code -32000)").is_some());
        assert!(auth_failure(Agent::Antigravity, "Error: Please sign in to view available models. Launch the CLI without arguments to sign in.").is_some());
        // Other failures are just failures.
        assert!(auth_failure(Agent::Claude, "error: tests failed").is_none());
        assert!(auth_failure(Agent::Claude, "Error: Not logged in to GitHub").is_some(), "kept simple: says not logged in");
        assert!(auth_failure(Agent::Codex, "Failed to authenticate").is_none(), "Claude's wording only for Claude");
    }
}
