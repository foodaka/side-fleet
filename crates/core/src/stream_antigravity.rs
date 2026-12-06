//! Mapping of Antigravity CLI `agy -p ... --output-format stream-json` lines to run events.
//!
//! Every line is `{"event": <kind>, <kind>: {...}}`, one of three kinds (Antigravity's
//! headless mode docs, https://antigravity.google/docs/cli/headless):
//!
//! * `init`, once: `conversation_id` (resumable with `--conversation <id>`) and
//!   `init{cwd, tools, permission_mode, model?}`
//! * `step_update`, per step: `step_index`, `state` (`ACTIVE` while it runs, then `DONE`),
//!   `step_type` (`user_input`, `agent_response`, `tool`, `checkpoint`, ...), and
//!   `text_delta` (a piece of the reply), `usage`, `tool_name`,
//!   `tool_info{name, parameters, output, error?{type, message}}` or `subagent_info`
//! * `result`, once at the end: `conversation_id`, `status` (`SUCCESS`, `ERROR`,
//!   `CANCELED`, ...), `response`, `error?`, `duration_seconds`, `num_turns`, `usage`
//!
//! A reply streams as `ACTIVE` steps whose `text_delta`s add up, then a `DONE` with the
//! last piece; a short reply comes as a single `DONE`. Tool steps carry Antigravity's own
//! names and PascalCase parameters (`run_command{CommandLine}`, `view_file{AbsolutePath}`),
//! which become Claude Code's tool names so the page shows them the same way.

use std::collections::HashSet;
use std::time::Instant;

use crate::agent::relative_path;
use crate::redact::{redact, redact_json, summarize_tool_input};
use crate::stream::{context_payload, live_view, truncate_bytes, MappedLine, LIVE_TEXT, LIVE_TEXT_MAX_BYTES, TOOL_RESULT_MAX_BYTES};
use crate::NewEvent;
use serde_json::{json, Value};

pub struct AntigravityStream {
    model: String,
    cwd: String,
    started: Instant,
    session_id: Option<String>,
    /// The reply being generated: its step and its text so far, unredacted.
    text: Option<(u64, String)>,
    /// What the last live event showed.
    shown: String,
    last_text: String,
    /// Tool steps already shown as a `tool_use`.
    announced: HashSet<u64>,
    /// Tokens in the context window after the latest reply.
    context_used: Option<u64>,
    finished: bool,
}

impl AntigravityStream {
    pub fn new(model: &str, cwd: &str) -> Self {
        AntigravityStream {
            model: model.to_string(),
            cwd: cwd.to_string(),
            started: Instant::now(),
            session_id: None,
            text: None,
            shown: String::new(),
            last_text: String::new(),
            announced: HashSet::new(),
            context_used: None,
            finished: false,
        }
    }

    pub fn map_line(&mut self, line: &str) -> MappedLine {
        let line = line.trim();
        if line.is_empty() {
            return MappedLine::Events(vec![]);
        }
        let v: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => return MappedLine::Raw(truncate_bytes(&redact(line), TOOL_RESULT_MAX_BYTES)),
        };
        let mut out = Vec::new();
        match v.get("event").and_then(Value::as_str).unwrap_or("") {
            "init" => {
                let init = v.get("init").cloned().unwrap_or(Value::Null);
                let model = init.get("model").and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_string);
                self.start(v.get("conversation_id"), model, init.get("tools").cloned(), &mut out);
            }
            "step_update" => {
                let step = v.get("step_update").cloned().unwrap_or(Value::Null);
                self.start(step.get("conversation_id"), None, None, &mut out);
                self.step(&step, &mut out);
            }
            "result" => {
                let r = v.get("result").cloned().unwrap_or(Value::Null);
                self.start(r.get("conversation_id"), None, None, &mut out);
                out.extend(self.result(&r));
            }
            other => out.push(NewEvent { kind: "agent_other".into(), payload: json!({"type": other}) }),
        }
        MappedLine::Events(out)
    }

    /// `agent_init`, the first time the conversation's id is seen.
    fn start(&mut self, id: Option<&Value>, model: Option<String>, tools: Option<Value>, out: &mut Vec<NewEvent>) {
        if self.session_id.is_some() {
            return;
        }
        let Some(id) = id.and_then(Value::as_str).filter(|s| !s.is_empty()) else { return };
        self.session_id = Some(id.to_string());
        let model = model.or_else(|| (!self.model.is_empty()).then(|| self.model.clone()));
        out.push(NewEvent {
            kind: "agent_init".into(),
            payload: json!({
                "agent": "antigravity",
                "model": model,
                "session_id": id,
                "tools": tools.unwrap_or(Value::Null),
                "cwd": self.cwd,
            }),
        });
    }

    fn step(&mut self, step: &Value, out: &mut Vec<NewEvent>) {
        let index = step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
        let done = step.get("state").and_then(Value::as_str) == Some("DONE");
        let delta = step.get("text_delta").and_then(Value::as_str).unwrap_or("");
        match step.get("step_type").and_then(Value::as_str).unwrap_or("") {
            "agent_response" => {
                match &mut self.text {
                    Some((i, text)) if *i == index => text.push_str(delta),
                    _ => self.text = Some((index, delta.to_string())),
                }
                if !done {
                    let text = &self.text.as_ref().expect("set above").1;
                    if text.len() <= LIVE_TEXT_MAX_BYTES {
                        let view = live_view(text);
                        out.extend(self.show(view));
                    }
                    return;
                }
                let (_, text) = self.text.take().expect("set above");
                out.extend(self.show(String::new()));
                if let Some(usage) = step.get("usage") {
                    if usage.get("thinking_tokens").and_then(Value::as_u64).unwrap_or(0) > 0 {
                        out.push(NewEvent { kind: "assistant_thinking".into(), payload: json!({}) });
                    }
                    self.context_used = context_tokens(usage).or(self.context_used);
                }
                // Its replies end in a newline; the result's text doesn't, and the page
                // shows a result that differs from the last message as a message of its own.
                let text = text.trim_end();
                if !text.is_empty() {
                    self.last_text = text.to_string();
                    out.push(NewEvent { kind: "assistant_text".into(), payload: json!({"text": redact(text)}) });
                }
            }
            "tool" => self.tool(index, done, step, out),
            // The prompt itself, and Antigravity's own bookkeeping.
            "user_input" | "checkpoint" | "" => {}
            _ if step.get("subagent_info").is_some() => self.tool(index, done, step, out),
            other if done => out.push(NewEvent { kind: "agent_other".into(), payload: json!({"type": other}) }),
            _ => {}
        }
    }

    fn tool(&mut self, index: u64, done: bool, step: &Value, out: &mut Vec<NewEvent>) {
        let id = format!("step-{index}");
        let info = step.get("tool_info");
        if !self.announced.contains(&index) && (info.is_some() || step.get("subagent_info").is_some() || done) {
            self.announced.insert(index);
            let (name, summary) = match step.get("subagent_info") {
                Some(sub) => ("Task".to_string(), subagent_summary(sub)),
                None => {
                    let raw = info
                        .and_then(|i| i.get("name"))
                        .or_else(|| step.get("tool_name"))
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    let params = info.and_then(|i| i.get("parameters")).cloned().unwrap_or(Value::Null);
                    self.describe(raw, &params)
                }
            };
            out.push(NewEvent { kind: "tool_use".into(), payload: json!({"id": id, "name": name, "summary": summary}) });
        }
        if !done {
            return;
        }
        let error = info.and_then(|i| i.get("error")).filter(|e| !e.is_null());
        let content = match error {
            Some(e) => e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string()),
            None => match info.and_then(|i| i.get("output")) {
                Some(Value::String(s)) => s.clone(),
                Some(v) if !v.is_null() => v.to_string(),
                _ => String::new(),
            },
        };
        let content = content.replace("\r\n", "\n");
        out.push(NewEvent {
            kind: "tool_result".into(),
            payload: json!({
                "tool_use_id": id,
                "is_error": error.is_some(),
                "content": truncate_bytes(&redact(&content), TOOL_RESULT_MAX_BYTES),
                "truncated": content.len() > TOOL_RESULT_MAX_BYTES,
            }),
        });
    }

    /// Antigravity's tools as Claude Code's, so the page renders them alike. Both its
    /// current names (`read_file{Path}`) and the older ones (`view_file{AbsolutePath}`).
    fn describe(&self, tool: &str, params: &Value) -> (String, String) {
        let s = |keys: &[&str]| keys.iter().find_map(|k| params.get(*k).and_then(Value::as_str)).unwrap_or("").to_string();
        let path = |keys: &[&str]| relative_path(&s(keys), &self.cwd);
        let file = || path(&["AbsolutePath", "Path", "TargetFile", "path", "file_path"]);
        let (name, input) = match tool {
            "run_command" => ("Bash", json!({"command": s(&["CommandLine", "command"])})),
            "view_file" | "read_file" => ("Read", json!({"file_path": file()})),
            "write_to_file" | "write_file" => ("Write", json!({"file_path": file()})),
            "replace_file_content" | "multi_replace_file_content" | "edit_file" | "sed_file" => ("Edit", json!({"file_path": file()})),
            "grep_search" => {
                let dir = s(&["SearchPath", "SearchDirectory"]);
                let dir = (!dir.is_empty()).then(|| relative_path(&dir, &self.cwd));
                ("Grep", json!({"pattern": s(&["Query", "Pattern"]), "path": dir}))
            }
            "find_by_name" => ("Glob", json!({"pattern": s(&["Pattern", "Query"])})),
            "list_dir" => ("Glob", json!({"pattern": path(&["DirectoryPath", "Path"])})),
            "search_web" => ("WebSearch", json!({"query": s(&["query", "Query"])})),
            "read_url_content" | "open_browser_url" => ("WebFetch", json!({"url": s(&["Url", "url"])})),
            other => {
                // Antigravity's own one-line description of the call, when it gives one.
                let summary = s(&["toolSummary"]);
                let summary = if summary.is_empty() { summarize_tool_input(other, &redact_json(params)) } else { truncate_bytes(&redact(&summary), 240) };
                return (other.to_string(), summary);
            }
        };
        let input = match input {
            Value::Object(m) => Value::Object(m.into_iter().filter(|(_, v)| !v.is_null()).collect()),
            v => v,
        };
        (name.into(), summarize_tool_input(name, &input))
    }

    fn result(&mut self, r: &Value) -> Vec<NewEvent> {
        if self.finished {
            return vec![];
        }
        self.finished = true;
        let mut out: Vec<NewEvent> = self.show(String::new()).into_iter().collect();
        let status = r.get("status").and_then(Value::as_str).unwrap_or("");
        let is_error = status != "SUCCESS";
        let error = r.get("error").and_then(Value::as_str).filter(|e| !e.is_empty());
        let text = match (is_error, error) {
            (true, Some(e)) => e.to_string(),
            (true, None) => format!("Antigravity ended with status {}", if status.is_empty() { "unknown" } else { status }),
            (false, _) => r.get("response").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| self.last_text.clone()),
        };
        let duration_ms = r.get("duration_seconds").and_then(Value::as_f64).map(|s| (s * 1000.0).round() as u64);
        out.push(NewEvent {
            kind: "result".into(),
            payload: json!({
                "subtype": if is_error { "error" } else { "success" },
                "is_error": is_error,
                "result": redact(text.trim_end()),
                "duration_ms": duration_ms.unwrap_or_else(|| self.started.elapsed().as_millis() as u64),
                "num_turns": r.get("num_turns").cloned().unwrap_or(Value::Null),
                // A subscription or the Gemini API's own billing: Antigravity reports no price.
                "total_cost_usd": Value::Null,
                "usage": usage(r.get("usage")),
                "session_id": self.session_id,
                // Antigravity does not say how big the model's window is.
                "context": self.context_used.map(|used| context_payload(used, None)),
            }),
        });
        out
    }

    /// The `result` event when stdout closed without one (the CLI crashed or was killed).
    pub fn finish(&mut self, exit_ok: bool) -> Vec<NewEvent> {
        if self.finished || self.session_id.is_none() && exit_ok {
            return vec![];
        }
        let why = if exit_ok { "Antigravity stopped without a result" } else { "Antigravity exited with an error" };
        self.result(&json!({"status": "ERROR", "error": why}))
    }

    /// The live event for `view`, unless the page already shows it.
    fn show(&mut self, view: String) -> Option<NewEvent> {
        if view == self.shown {
            return None;
        }
        self.shown = view.clone();
        Some(NewEvent { kind: LIVE_TEXT.into(), payload: json!({"text": view}) })
    }
}

/// The run's token counts as opencode's are named (`input`, `output`, ...): keys with
/// "token" in them would be redacted as secrets on the way to the page.
fn usage(u: Option<&Value>) -> Value {
    let Some(Value::Object(u)) = u else { return Value::Null };
    let names = [("input_tokens", "input"), ("output_tokens", "output"), ("thinking_tokens", "reasoning"), ("cache_read_tokens", "cache_read"), ("total_tokens", "total")];
    Value::Object(names.iter().filter_map(|(from, to)| u.get(*from).filter(|v| v.is_number()).map(|v| (to.to_string(), v.clone()))).collect())
}

/// An Antigravity tool call as the policy engine knows it: Claude Code's tool name and
/// input, with paths as Antigravity gave them. Antigravity's bookkeeping tools map to
/// Claude Code's, so they count as the agent's own and are not held for a person. A tool
/// with no counterpart keeps its own name and is treated as protected.
pub fn claude_call(tool: &str, args: &Value) -> (String, Value) {
    let s = |keys: &[&str]| keys.iter().find_map(|k| args.get(*k).and_then(Value::as_str)).unwrap_or("").to_string();
    let path = || s(&["AbsolutePath", "Path", "TargetFile", "path", "file_path"]);
    match tool {
        "run_command" => ("Bash".into(), json!({"command": s(&["CommandLine", "command"])})),
        "view_file" | "read_file" => ("Read".into(), json!({"file_path": path()})),
        "write_to_file" | "write_file" => ("Write".into(), json!({"file_path": path()})),
        "replace_file_content" | "multi_replace_file_content" | "edit_file" | "sed_file" => ("Edit".into(), json!({"file_path": path()})),
        "grep_search" => ("Grep".into(), json!({"pattern": s(&["Query", "Pattern"]), "path": s(&["SearchPath", "SearchDirectory"])})),
        "find_by_name" => ("Glob".into(), json!({"pattern": s(&["Pattern", "Query"])})),
        "list_dir" => ("Glob".into(), json!({"pattern": s(&["DirectoryPath", "Path"])})),
        "search_web" => ("WebSearch".into(), json!({"query": s(&["query", "Query"])})),
        "read_url_content" | "open_browser_url" => ("WebFetch".into(), json!({"url": s(&["Url", "url"])})),
        "call_mcp_tool" => (
            format!("mcp__{}__{}", s(&["ServerName"]), s(&["ToolName"])),
            args.get("Arguments").cloned().unwrap_or_else(|| json!({})),
        ),
        // The agent's plan, questions, subagents and background commands.
        "update_steps" => ("TodoWrite".into(), args.clone()),
        "ask_question" => ("AskUserQuestion".into(), args.clone()),
        "invoke_subagent" | "define_subagent" | "send_message" | "manage_subagents" => ("Task".into(), args.clone()),
        "command_status" | "manage_task" => ("BashOutput".into(), args.clone()),
        "list_resources" => ("ListMcpResourcesTool".into(), args.clone()),
        "read_resource" => ("ReadMcpResourceTool".into(), args.clone()),
        other => (other.to_string(), args.clone()),
    }
}

/// What Antigravity's headless mode says on stderr when it refuses a tool it could not
/// ask about, for example `jetski: no output produced ... a tool required the "command"
/// permission that headless mode cannot prompt for, so it was auto-denied. ...`.
/// Returns the permission that was refused (`command`), or None for any other line.
pub fn permission_denial(line: &str) -> Option<String> {
    let l = line.to_lowercase();
    if !l.contains("permission") || !(l.contains("auto-denied") || l.contains("soft-denied") || l.contains("cannot prompt")) {
        return None;
    }
    let action = line.split_once("required the \"").map(|(_, rest)| rest.split('"').next().unwrap_or_default().trim()).unwrap_or_default();
    Some(if action.is_empty() { "a tool".to_string() } else { action.to_string() })
}

/// Tokens in the context window after a reply: what the model read (new and from the
/// cache) and what it wrote, which the next call reads.
fn context_tokens(usage: &Value) -> Option<u64> {
    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    usage.get("input_tokens")?.as_u64()?;
    Some(n("input_tokens") + n("cache_read_tokens") + n("output_tokens"))
}

/// `subagent_info{subagents:[{type_name, role}]}` as "role (type)", one per subagent.
fn subagent_summary(sub: &Value) -> String {
    let parts: Vec<String> = sub
        .get("subagents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|a| {
            let role = a.get("role").and_then(Value::as_str).unwrap_or("");
            let ty = a.get("type_name").and_then(Value::as_str).unwrap_or("");
            match (role.is_empty(), ty.is_empty()) {
                (false, false) => format!("{role} ({ty})"),
                (false, true) => role.to_string(),
                _ => ty.to_string(),
            }
        })
        .filter(|s| !s.is_empty())
        .collect();
    truncate_bytes(&redact(&parts.join(", ")), 240)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CID: &str = "c3b66b04-872b-4fbe-a3a4-058a026ef20a";

    fn feed(s: &mut AntigravityStream, lines: &str) -> Vec<NewEvent> {
        lines
            .lines()
            .flat_map(|l| match s.map_line(l) {
                MappedLine::Events(e) => e,
                MappedLine::Raw(r) => panic!("raw line {r}"),
            })
            .collect()
    }

    #[test]
    fn maps_a_run() {
        let mut s = AntigravityStream::new("gemini-4-neon-high", "/home/u/app");
        let mut e = feed(&mut s, include_str!("../tests/fixtures/antigravity_run.jsonl"));
        assert!(s.finish(true).is_empty(), "the run had its result");
        e.retain(|e| e.kind != LIVE_TEXT);
        let kinds: Vec<&str> = e.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            vec![
                "agent_init",
                "assistant_thinking",
                "assistant_text",
                "tool_use",
                "tool_result",
                "tool_use",
                "tool_result",
                "tool_use",
                "tool_result",
                "tool_use",
                "tool_result",
                "assistant_text",
                "result"
            ]
        );
        assert_eq!(e[0].payload["session_id"], CID);
        assert_eq!(e[0].payload["model"], "gemini-4-neon-high");
        assert_eq!(e[0].payload["agent"], "antigravity");
        assert_eq!(e[2].payload["text"], "I'll run the tests first.");
        assert_eq!(e[3].payload, json!({"id": "step-3", "name": "Bash", "summary": "cargo test"}));
        assert_eq!(e[4].payload["tool_use_id"], "step-3");
        assert_eq!(e[4].payload["content"], "test result: FAILED. 11 passed; 1 failed\n");
        assert_eq!(e[5].payload["name"], "Read");
        assert_eq!(e[5].payload["summary"], "src/lib.rs");
        assert_eq!(e[7].payload["name"], "Edit");
        assert_eq!(e[7].payload["summary"], "src/lib.rs");
        assert_eq!(e[8].payload["is_error"], true);
        assert_eq!(e[8].payload["content"], "target content not found in file");
        assert_eq!(e[9].payload["name"], "Edit", "the retry, with the current tool name");
        assert_eq!(e[11].payload["text"], "Fixed the off-by-one in `parse_range`; all 12 tests pass.");
        let r = &e[12].payload;
        assert_eq!(r["is_error"], false);
        assert_eq!(r["result"], "Fixed the off-by-one in `parse_range`; all 12 tests pass.");
        assert_eq!(r["session_id"], CID);
        assert_eq!(r["duration_ms"], 41250);
        assert_eq!(r["num_turns"], 1);
        assert_eq!(r["total_cost_usd"], Value::Null);
        assert_eq!(r["usage"], json!({"input": 33000, "output": 700, "reasoning": 380, "cache_read": 28200, "total": 61900}));
        let stored = crate::redact::redact_json(r);
        assert_eq!(stored["usage"], r["usage"], "nothing in it reads as a secret");
        assert_eq!(r["context"], json!({"used": 1200 + 28000 + 150, "limit": null}), "the last reply's, not the sum");
    }

    #[test]
    fn streams_the_reply_live() {
        let mut s = AntigravityStream::new("", "/home/u/app");
        let e = feed(
            &mut s,
            &format!(
                r#"{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"Looking at "}}}}
{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"the parser now"}}}}
{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":2,"state":"DONE","step_type":"agent_response","text_delta":".\n"}}}}"#
            ),
        );
        let kinds: Vec<&str> = e.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, vec!["agent_init", LIVE_TEXT, LIVE_TEXT, LIVE_TEXT, "assistant_text"]);
        assert_eq!(e[0].payload["model"], Value::Null, "the machine's default model");
        assert_eq!(e[1].payload["text"], "Looking at ");
        assert_eq!(e[2].payload["text"], "Looking at the parser ", "not the unfinished last word");
        assert_eq!(e[3].payload["text"], "", "the live text is cleared as the reply lands");
        assert_eq!(e[4].payload["text"], "Looking at the parser now.", "and the result's text, so the page shows it once");
    }

    #[test]
    fn errors_fail_the_run() {
        let mut s = AntigravityStream::new("gemini-4-neon-high", "/home/u/app");
        let e = feed(
            &mut s,
            r#"{"event":"result","result":{"conversation_id":"","status":"ERROR","response":"","error":"authentication required: run agy to sign in","duration_seconds":0,"num_turns":0}}"#,
        );
        assert_eq!(e.len(), 1, "no conversation, so no agent_init");
        assert_eq!(e[0].payload["is_error"], true);
        assert_eq!(e[0].payload["result"], "authentication required: run agy to sign in");
        assert!(crate::auth_failure(crate::Agent::Antigravity, e[0].payload["result"].as_str().unwrap()).is_some());
        assert!(s.finish(false).is_empty(), "only one result");

        let mut s = AntigravityStream::new("", "/home/u/app");
        let e = feed(&mut s, &format!(r#"{{"event":"result","result":{{"conversation_id":"{CID}","status":"CANCELED","response":""}}}}"#));
        assert_eq!(e[1].payload["is_error"], true);
        assert_eq!(e[1].payload["result"], "Antigravity ended with status CANCELED");
    }

    #[test]
    fn a_crash_still_reports_a_result() {
        let mut s = AntigravityStream::new("", "/home/u/app");
        feed(&mut s, &format!(r#"{{"event":"init","conversation_id":"{CID}","init":{{"cwd":"/home/u/app","tools":[]}}}}"#));
        let r = s.finish(false);
        assert_eq!(r[0].payload["is_error"], true);
        assert_eq!(r[0].payload["session_id"], CID);
        let mut s = AntigravityStream::new("", "/home/u/app");
        assert_eq!(s.finish(false)[0].payload["result"], "Antigravity exited with an error");
        let mut s = AntigravityStream::new("", "/home/u/app");
        assert!(s.finish(true).is_empty(), "nothing ran and nothing failed");
    }

    #[test]
    fn subagents_and_unknown_tools() {
        let mut s = AntigravityStream::new("", "/home/u/app");
        let e = feed(
            &mut s,
            &format!(
                r#"{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":5,"state":"ACTIVE","step_type":"subagent","subagent_info":{{"subagents":[{{"type_name":"research","role":"Read the API docs","conversation_id":"x"}}]}}}}}}
{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":6,"state":"DONE","step_type":"tool","tool_name":"generate_image","tool_info":{{"name":"generate_image","parameters":{{"Prompt":"a logo","toolSummary":"Generating a logo"}},"output":"saved logo.png"}}}}}}
{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":7,"state":"DONE","step_type":"tool","tool_name":"command_status"}}}}"#
            ),
        );
        assert_eq!(e[1].payload, json!({"id": "step-5", "name": "Task", "summary": "Read the API docs (research)"}));
        assert_eq!(e[2].payload["name"], "generate_image");
        assert_eq!(e[2].payload["summary"], "Generating a logo");
        assert_eq!(e[3].payload["content"], "saved logo.png");
        assert_eq!(e[4].payload["name"], "command_status", "a step without tool_info still shows");
        assert_eq!(e[5].kind, "tool_result");
    }

    #[test]
    fn maps_calls_for_the_policy_engine() {
        let (n, i) = claude_call("run_command", &json!({"CommandLine": "cargo test"}));
        assert_eq!((n.as_str(), i), ("Bash", json!({"command": "cargo test"})));
        let (n, i) = claude_call("write_file", &json!({"Path": "/w/a.rs", "Content": "x"}));
        assert_eq!((n.as_str(), i), ("Write", json!({"file_path": "/w/a.rs"})));
        let (n, i) = claude_call("call_mcp_tool", &json!({"ServerName": "linter", "ToolName": "run", "Arguments": {"a": 1}}));
        assert_eq!((n.as_str(), i), ("mcp__linter__run", json!({"a": 1})));
        assert_eq!(claude_call("update_steps", &json!({})).0, "TodoWrite");
        assert_eq!(claude_call("schedule", &json!({})).0, "schedule", "a tool with no counterpart keeps its name");
    }

    #[test]
    fn spots_the_headless_denial_notice() {
        let line = "jetski: no output produced - a tool required the \"command\" permission that headless mode cannot prompt for, so it was auto-denied. Add an allow-rule under permissions.allow in settings.json (e.g. command(<target>)).";
        assert_eq!(permission_denial(line).as_deref(), Some("command"));
        assert_eq!(permission_denial("warning: a tool required the \"write_file\" permission and was soft-denied").as_deref(), Some("write_file"));
        assert_eq!(permission_denial("a permission was soft-denied").as_deref(), Some("a tool"));
        assert_eq!(permission_denial("Please sign in to view available models."), None);
        assert_eq!(permission_denial("the command permission is fine"), None);
    }

    #[test]
    fn redacts_tool_input_and_output() {
        let mut s = AntigravityStream::new("", "/home/u/app");
        let e = feed(
            &mut s,
            &format!(
                r#"{{"event":"step_update","step_update":{{"conversation_id":"{CID}","step_index":4,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{{"name":"run_command","parameters":{{"CommandLine":"export GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz1234 && gh pr list"}},"output":"API_KEY=supersecretvalue99"}}}}}}"#
            ),
        );
        let all = serde_json::to_string(&e).unwrap();
        assert!(!all.contains("ghp_abc"), "{all}");
        assert!(!all.contains("supersecretvalue99"), "{all}");
        assert!(all.contains("gh pr list"));
    }
}
