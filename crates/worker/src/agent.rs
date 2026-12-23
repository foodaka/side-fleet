//! Spawns the agent CLI in its own process group, maps its stdout lines to
//! events, and kills the whole group on stop. Testable with any executable
//! that prints stream-json lines (see tests/fixtures/fake_claude.sh).

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use sidefleet_core::{SecretString, redact, result_usage_limit, Agent, AgentStream, MappedLine, NewEvent, RunStatus, UsageLimit, ASK_MODE};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::Pid;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};

/// Process groups of agents currently running, so a shutting-down worker can
/// kill them instead of leaving orphans that keep consuming the user's plan.
static LIVE_GROUPS: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());

fn track(pid: i32) {
    LIVE_GROUPS.lock().unwrap_or_else(|e| e.into_inner()).push(pid);
}
fn untrack(pid: i32) {
    LIVE_GROUPS.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| *p != pid);
}

/// Kill every agent this process started. Called on Ctrl-C / SIGTERM.
pub fn kill_all_agents() -> usize {
    let pids: Vec<i32> = LIVE_GROUPS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for pid in &pids {
        let _ = killpg(Pid::from_raw(*pid), Signal::SIGTERM);
    }
    if !pids.is_empty() {
        std::thread::sleep(Duration::from_millis(800));
        for pid in &pids {
            let _ = killpg(Pid::from_raw(*pid), Signal::SIGKILL);
        }
    }
    pids.len()
}

/// Tells Claude Code how its output reaches the person: images it reads show on the page.
pub const CLAUDE_PAGE_HINT: &str = "The user follows this session on Sidefleet, a web page (often on their phone) that shows your messages, \
your tool calls and any image a tool returns. When the user asks to see something visual, such as a screenshot, save it as a \
PNG or JPEG file and open it with the Read tool: that is how it appears on their page.";

/// Added to [`CLAUDE_PAGE_HINT`] when the `show_html` tool is there.
pub const CLAUDE_SHOW_HTML_HINT: &str = " When you make an HTML page for the user to look at, such as a prototype, a mockup, a chart or a report, \
show it with the show_html tool: the page shows it live, and the user can open it full screen.";

#[derive(Debug, Clone)]
pub struct AgentSpec {
    pub agent: Agent,
    /// Executable, e.g. `claude` or an absolute path.
    pub bin: String,
    pub task: String,
    /// Empty means the agent's own default (Codex, opencode).
    pub model: String,
    /// Reasoning effort (`Agent::efforts`); None means the agent's default.
    pub effort: Option<String>,
    pub cwd: PathBuf,
    /// Claude Code's permission mode names; mapped onto each agent's own controls.
    pub permission_mode: String,
    /// Claude Code only.
    pub max_turns: Option<u32>,
    /// Appended to the Claude Code command line (`--claude-arg`).
    pub extra_args: Vec<String>,
    /// Continue an earlier session of the same agent on this machine.
    pub resume_session_id: Option<String>,
    /// Image files the user attached, for the agent to look at.
    pub images: Vec<PathBuf>,
    /// Other files the user attached (markdown, text, code, PDFs), for the agent to read.
    pub files: Vec<PathBuf>,
    /// "Ask me" with Claude Code: where its permission prompts go (see [`crate::approval`]).
    pub approval: Option<ApprovalHook>,
    /// Claude Code: the `PreToolUse` hook that checks every tool call against the org's
    /// policies. The same socket as `approval`.
    pub policy_hook: Option<ApprovalHook>,
    /// Claude Code: this binary (`sidefleet`), which serves the `show_html` tool
    /// (see [`crate::page`]). None: the agent can't show pages.
    pub mcp_exe: Option<PathBuf>,
    /// True when this run is bound to a budget envelope (enables fail-closed OpenRouter config
    /// and suppresses signed_out/usage_limit reporting).
    pub budgeted: bool,
    /// Scoped per-run OpenRouter API key held in zeroizing memory (Debug always redacts).
    pub openrouter_key: Option<SecretString>,
}

/// How Claude Code reaches the page for a permission: `exe approval-mcp --socket <socket>`.
#[derive(Debug, Clone)]
pub struct ApprovalHook {
    /// This binary (`sidefleet`), which serves the prompt tool.
    pub exe: PathBuf,
    pub socket: PathBuf,
    /// How long a question waits before it is denied.
    pub timeout: Duration,
    /// The policy hook only: the org just watches, so nothing is ever blocked.
    pub watch: bool,
}

impl AgentSpec {
    pub fn args(&self) -> Vec<String> {
        match self.agent {
            Agent::Claude => self.claude_args(),
            Agent::Codex => self.codex_args(),
            Agent::Opencode => self.opencode_args(),
            Agent::Antigravity => self.antigravity_args(),
        }
    }

    /// The task as the agent gets it. Claude Code has no image or file flag: it
    /// is told where they are and opens them with its Read tool. Codex gets
    /// images as flags and is told where the files are; Antigravity is told where
    /// both are. Claude Code's `ultrathink` and `ultracode` are keywords in the
    /// message, not flags.
    fn prompt(&self) -> String {
        let mut p = self.task.clone();
        match self.agent {
            Agent::Opencode => return p,
            Agent::Antigravity => {
                if !self.images.is_empty() {
                    p.push_str(&Self::attached_note("an image", "images", "look at", "", &self.images));
                }
                if !self.files.is_empty() {
                    p.push_str(&Self::attached_note("a file", "files", "read", "", &self.files));
                }
                return p;
            }
            Agent::Codex => {
                if !self.files.is_empty() {
                    p.push_str(&Self::attached_note("a file", "files", "read", "", &self.files));
                }
                return p;
            }
            Agent::Claude => {}
        }
        if let Some(k @ ("ultrathink" | "ultracode")) = self.effort.as_deref() {
            p.push_str(&format!("\n\n{k}"));
        }
        if !self.images.is_empty() {
            p.push_str(&Self::attached_note("an image", "images", "open", " with the Read tool", &self.images));
        }
        if !self.files.is_empty() {
            p.push_str(&Self::attached_note("a file", "files", "read", " with the Read tool", &self.files));
        }
        p
    }

    fn attached_note(one: &str, many: &str, verb: &str, how: &str, paths: &[PathBuf]) -> String {
        let list: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
        let (what, them) = if list.len() == 1 { (one, "it") } else { (many, "them") };
        format!("\n\nThe user attached {what} for this message; {verb} {them}{how}:\n{}", list.join("\n"))
    }

    /// Claude Code's `--effort` level: ultracode runs at xhigh, ultrathink at the session's default.
    fn claude_effort(&self) -> Option<&str> {
        match self.effort.as_deref()? {
            "ultrathink" => None,
            "ultracode" => Some("xhigh"),
            e => Some(e),
        }
    }

    fn claude_args(&self) -> Vec<String> {
        let mut a = vec![
            "-p".to_string(),
            self.prompt(),
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            // Text as it is generated, shown live on the page (see `ClaudeStream`).
            "--include-partial-messages".into(),
            "--model".into(),
            self.model.clone(),
            "--permission-mode".into(),
            // "Ask me" edits files on its own and asks about everything else.
            if self.permission_mode == ASK_MODE { "acceptEdits".into() } else { self.permission_mode.clone() },
        ];
        // One `sidefleet` MCP server: `show_html` always, the prompt tool with "Ask me".
        // Each flag that takes a list is followed by another flag, which ends the list.
        let ask = self.approval.as_ref().filter(|_| self.permission_mode == ASK_MODE);
        if let Some(exe) = ask.map(|h| &h.exe).or(self.mcp_exe.as_ref()) {
            a.push("--mcp-config".into());
            a.push(crate::approval::mcp_config(exe, ask.map(|h| h.socket.as_path())));
            a.push("--allowedTools".into());
            a.push(sidefleet_core::SHOW_HTML_TOOL.into());
        }
        if ask.is_some() {
            a.push("--permission-prompt-tool".into());
            a.push(crate::approval::PROMPT_TOOL.into());
        }
        if let Some(h) = &self.policy_hook {
            a.push("--settings".into());
            a.push(crate::approval::hook_settings(&h.exe, &h.socket, h.timeout, h.watch));
        }
        if let Some(e) = self.claude_effort() {
            a.extend(["--effort".to_string(), e.to_string()]);
        }
        if let Some(sid) = &self.resume_session_id {
            a.push("--resume".into());
            a.push(sid.clone());
        }
        if let Some(n) = self.max_turns {
            a.push("--max-turns".into());
            a.push(n.to_string());
        }
        // The images and files live outside the workspace; let Claude Code read them.
        let mut dirs: Vec<&std::path::Path> = self.images.iter().chain(&self.files).filter_map(|p| p.parent()).collect();
        dirs.sort();
        dirs.dedup();
        for d in dirs {
            a.push(format!("--add-dir={}", d.to_string_lossy()));
        }
        if !self.extra_args.iter().any(|x| x.starts_with("--append-system-prompt")) {
            a.push("--append-system-prompt".into());
            let show = ask.is_some() || self.mcp_exe.is_some();
            a.push(if show { format!("{CLAUDE_PAGE_HINT}{CLAUDE_SHOW_HTML_HINT}") } else { CLAUDE_PAGE_HINT.into() });
        }
        a.extend(self.extra_args.iter().cloned());
        a
    }

    /// `codex exec [resume] --json ... -- [<session>] <task>`. Permissions map onto
    /// Codex's sandbox: read only, writes inside the workspace, or no sandbox.
    fn codex_args(&self) -> Vec<String> {
        let mut a: Vec<String> = vec!["exec".into()];
        if self.resume_session_id.is_some() {
            a.push("resume".into());
        }
        a.extend(["--json".into(), "--skip-git-repo-check".into()]);
        match self.permission_mode.as_str() {
            "bypassPermissions" => a.push("--dangerously-bypass-approvals-and-sandbox".into()),
            "plan" => a.extend(["-c".into(), "sandbox_mode=\"read-only\"".into()]),
            _ => a.extend(["-c".into(), "sandbox_mode=\"workspace-write\"".into()]),
        }
        if !self.model.is_empty() {
            a.extend(["-m".into(), self.model.clone()]);
        }
        if let Some(e) = &self.effort {
            a.extend(["-c".into(), format!("model_reasoning_effort=\"{e}\"")]);
        }
        for img in &self.images {
            a.push(format!("--image={}", img.to_string_lossy()));
        }
        // `--` so a task starting with `-` is never read as a flag.
        a.push("--".into());
        if let Some(sid) = &self.resume_session_id {
            a.push(sid.clone());
        }
        a.push(self.prompt());
        a
    }

    /// `opencode run --format json ...` with the task on stdin: opencode quotes
    /// argv words that contain spaces before sending them to the model.
    fn opencode_args(&self) -> Vec<String> {
        let mut a: Vec<String> = vec!["run".into(), "--format".into(), "json".into()];
        if !self.model.is_empty() {
            a.extend(["--model".into(), self.model.clone()]);
        }
        if let Some(sid) = &self.resume_session_id {
            a.extend(["--session".into(), sid.clone()]);
        }
        match self.permission_mode.as_str() {
            "plan" => a.extend(["--agent".into(), "plan".into()]),
            // `--auto` is newer (1.18); this alias works from 1.4.
            "bypassPermissions" => a.push("--dangerously-skip-permissions".into()),
            _ => {}
        }
        for f in self.images.iter().chain(&self.files) {
            a.push(format!("--file={}", f.to_string_lossy()));
        }
        a
    }

    /// `agy -p <task> --output-format stream-json ...`, Antigravity's headless mode: Google's
    /// own CLI under the machine's Google sign-in. Permissions map onto its execution modes.
    /// Its model ids carry the reasoning effort (`gemini-4-neon-high`), so there is no `--effort`.
    fn antigravity_args(&self) -> Vec<String> {
        let mut a: Vec<String> = vec!["-p".into(), self.prompt(), "--output-format".into(), "stream-json".into()];
        if !self.model.is_empty() {
            a.extend(["--model".into(), self.model.clone()]);
        }
        if let Some(sid) = &self.resume_session_id {
            a.extend(["--conversation".into(), sid.clone()]);
        }
        match self.permission_mode.as_str() {
            "bypassPermissions" => a.push("--dangerously-skip-permissions".into()),
            "plan" => a.extend(["--mode".into(), "plan".into()]),
            // Nothing relays Antigravity's questions yet, so "Ask me" works like "Read & edit
            // files": edits go ahead, and what would need asking is declined.
            "acceptEdits" | ASK_MODE => a.extend(["--mode".into(), "accept-edits".into()]),
            // Antigravity's own default: `auto` where the machine has its sandbox.
            _ => {}
        }
        // The images and files live outside the workspace; let Antigravity read them.
        let mut dirs: Vec<&std::path::Path> = self.images.iter().chain(&self.files).filter_map(|p| p.parent()).collect();
        dirs.sort();
        dirs.dedup();
        for d in dirs {
            a.push(format!("--add-dir={}", d.to_string_lossy()));
        }
        a
    }

    /// Inline `OPENCODE_CONFIG_CONTENT` registering the local Ollama OpenAI-compatible
    /// provider when running an `ollama/<model>` task, so Ollama works zero-config without
    /// requiring a manual `opencode.json` entry on every worker.
    pub fn ollama_opencode_config(model: &str, ollama_host: Option<&str>) -> Option<String> {
        let tag = model.trim().strip_prefix("ollama/")?.trim();
        if tag.is_empty() {
            return None;
        }
        let base = crate::detect::ollama_api_base(ollama_host);
        let cfg = json!({
            "provider": {
                "ollama": {
                    "npm": "@ai-sdk/openai-compatible",
                    "name": "Ollama (local)",
                    "options": {
                        "baseURL": format!("{base}/v1"),
                    },
                    "models": {
                        tag: { "name": tag },
                    },
                }
            }
        });
        Some(cfg.to_string())
    }

    /// Environment for the agent process, on top of the worker's own.
    /// Build a fail-closed `OPENCODE_CONFIG_CONTENT` JSON string for a budgeted OpenRouter run.
    /// Pins `baseURL`, restricts `enabled_providers` to `["openrouter"]`, and pins `small_model`.
    pub fn budgeted_openrouter_opencode_config(model: &str, api_key: &str) -> String {
        json!({
            "$schema": "https://opencode.ai/config.json",
            "enabled_providers": ["openrouter"],
            "small_model": model,
            "provider": {
                "openrouter": {
                    "options": {
                        "baseURL": crate::openrouter::DEFAULT_OPENROUTER_BASE_URL,
                        "apiKey": api_key,
                    }
                }
            }
        })
        .to_string()
    }

    pub fn env(&self) -> Vec<(&'static str, String)> {
        match self.agent {
            Agent::Opencode => {
                // Merged into opencode's permission config. Its default allows
                // everything, so "Read & edit files" denies the shell like Claude
                // Code's acceptEdits, and "Read only" denies everything that writes.
                let perms = match self.permission_mode.as_str() {
                    "plan" => Some(r#"{"edit":"deny","bash":"deny","webfetch":"deny"}"#),
                    // Nothing relays opencode's questions yet, so "Ask me" refuses like acceptEdits.
                    "acceptEdits" | ASK_MODE => Some(r#"{"bash":"deny"}"#),
                    _ => None,
                };
                let mut env = vec![("OPENCODE_DISABLE_AUTOUPDATE", "1".to_string())];
                if let Some(p) = perms {
                    env.push(("OPENCODE_PERMISSION", p.to_string()));
                }
                if self.budgeted {
                    if let Some(key) = &self.openrouter_key {
                        let cfg = Self::budgeted_openrouter_opencode_config(&self.model, key.expose_secret());
                        env.push(("OPENROUTER_API_KEY", key.expose_secret().to_string()));
                        env.push(("OPENCODE_CONFIG_CONTENT", cfg));
                    }
                } else if std::env::var_os("OPENCODE_CONFIG_CONTENT").is_none() {
                    let host = std::env::var("OLLAMA_HOST").ok();
                    if let Some(cfg) = Self::ollama_opencode_config(&self.model, host.as_deref()) {
                        env.push(("OPENCODE_CONFIG_CONTENT", cfg));
                    }
                }
                env
            }
            // Claude Code gives up on an MCP tool call after its own timeout; the
            // prompt tool waits as long as the person may take, plus a margin.
            Agent::Claude => match &self.approval {
                Some(h) if self.permission_mode == ASK_MODE && std::env::var_os("MCP_TOOL_TIMEOUT").is_none() => {
                    vec![("MCP_TOOL_TIMEOUT", (h.timeout + Duration::from_secs(60)).as_millis().to_string())]
                }
                _ => vec![],
            },
            Agent::Codex | Agent::Antigravity => vec![],
        }
    }

    /// Text written to the agent's stdin (then closed); None means no stdin.
    pub fn stdin(&self) -> Option<&str> {
        matches!(self.agent, Agent::Opencode).then_some(self.task.as_str())
    }

    /// Redacted command line for the `started` event and logs (task omitted).
    pub fn display_command(&self) -> String {
        let shown: Vec<String> = self
            .args()
            .iter()
            .map(|a| if a == &self.task || a == &self.prompt() { "<task>".to_string() } else { a.clone() })
            .collect();
        let stdin = if self.stdin().is_some() { " < <task>" } else { "" };
        redact(&format!("{} {}{stdin}", self.bin, shown.join(" ")))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: RunStatus,
    pub result: Value,
    /// The run failed on the account's usage limit (reported to the control plane).
    pub usage_limit: Option<UsageLimit>,
    /// The agent failed before doing anything because its sign-in on this machine has
    /// expired: its words, one line. The task goes back to the queue.
    pub signed_out: Option<String>,
}

impl Outcome {
    pub fn new(status: RunStatus, result: Value) -> Self {
        Outcome { status, result, usage_limit: None, signed_out: None }
    }
}

/// Event kinds that mean the agent got to work (so a later failure is the task's, not a
/// lost sign-in's). Text alone doesn't count: an API error can arrive as a message.
const WORK_KINDS: &[&str] = &["tool_use", "tool_result", "assistant_thinking"];

/// Run the agent to completion (or until `stop` becomes true). Events are
/// sent to `sink` as they happen. Returns the final status and result.
pub async fn execute(
    spec: AgentSpec,
    sink: mpsc::Sender<NewEvent>,
    mut stop: watch::Receiver<bool>,
) -> Outcome {
    let send = |ev: NewEvent| {
        let sink = sink.clone();
        async move {
            let _ = sink.send(ev).await;
        }
    };

    if spec.budgeted
        && (spec.agent != Agent::Opencode
            || !spec.model.starts_with("openrouter/")
            || spec.openrouter_key.as_ref().is_none_or(|k| k.is_empty()))
    {
        let msg = "refusing to start budgeted run: requires opencode, openrouter/ model, and scoped key".to_string();
        send(NewEvent { kind: "error".into(), payload: json!({"message": msg}) }).await;
        return Outcome::new(RunStatus::Failed, json!({"error": msg}));
    }

    let mut cmd = crate::detect::agent_command(&spec.bin);
    crate::env_clean::clean_child_env(&mut cmd);
    if spec.budgeted {
        crate::env_clean::strip_budget_provider_env(&mut cmd);
    }
    cmd.args(spec.args())
        .envs(spec.env())
        .current_dir(&spec.cwd)
        .stdin(if spec.stdin().is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0) // new process group so we can kill children too
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("failed to start {}: {e}", spec.bin);
            send(NewEvent { kind: "error".into(), payload: json!({"message": msg}) }).await;
            return Outcome::new(RunStatus::Failed, json!({"error": msg}));
        }
    };
    let pid = child.id().unwrap_or(0) as i32;
    track(pid);
    if let (Some(text), Some(mut stdin)) = (spec.stdin().map(str::to_string), child.stdin.take()) {
        // Written from a task so a large task cannot block reading stdout; dropping closes it.
        tokio::spawn(async move {
            let _ = stdin.write_all(text.as_bytes()).await;
        });
    }
    let mut stream = AgentStream::new(spec.agent, &spec.model, &spec.cwd.to_string_lossy());
    send(NewEvent {
        kind: "started".into(),
        payload: json!({"command": spec.display_command(), "cwd": spec.cwd.to_string_lossy(), "pid": pid}),
    })
    .await;

    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");
    let mut out_lines = BufReader::new(stdout).lines();
    let mut err_lines = BufReader::new(stderr).lines();

    let mut final_result: Option<Value> = None;
    let mut stderr_tail: Vec<String> = Vec::new();
    // What it printed that wasn't an event, and whether it did any work.
    let mut raw_tail: Vec<String> = Vec::new();
    let mut worked = false;
    let mut stopped = false;
    let mut stdout_done = false;
    let mut stderr_done = false;

    let exit_status = loop {
        tokio::select! {
            biased;
            changed = stop.changed(), if !stopped => {
                if changed.is_ok() && *stop.borrow() {
                    stopped = true;
                    kill_group(pid, &send).await;
                }
            }
            line = out_lines.next_line(), if !stdout_done => {
                match line {
                    Ok(Some(line)) => match stream.map_line(&line) {
                        MappedLine::Events(evs) => {
                            for ev in evs {
                                if ev.kind == "result" {
                                    final_result = Some(ev.payload.clone());
                                }
                                worked |= WORK_KINDS.contains(&ev.kind.as_str());
                                if ev.kind == "assistant_text" && raw_tail.len() < 50 {
                                    raw_tail.push(ev.payload.get("text").and_then(Value::as_str).unwrap_or_default().chars().take(2000).collect());
                                }
                                send(ev).await;
                            }
                        }
                        MappedLine::Raw(text) => {
                            if raw_tail.len() < 50 {
                                raw_tail.push(text.clone());
                            }
                            send(NewEvent { kind: "stderr".into(), payload: json!({"text": text, "stream": "stdout"}) }).await;
                        }
                    },
                    _ => stdout_done = true,
                }
            }
            line = err_lines.next_line(), if !stderr_done => {
                match line {
                    Ok(Some(line)) => {
                        let text = sidefleet_core::stream::truncate_bytes(&redact(&line), 2048);
                        if stderr_tail.len() < 50 {
                            stderr_tail.push(text.clone());
                        }
                        send(NewEvent { kind: "stderr".into(), payload: json!({"text": text, "stream": "stderr"}) }).await;
                    }
                    _ => stderr_done = true,
                }
            }
            status = child.wait(), if stdout_done && stderr_done => {
                break status;
            }
        }
    };

    untrack(pid);
    // Agents without a final result line (opencode) get one from what they printed.
    if !stopped {
        let ok = exit_status.as_ref().map(|s| s.success()).unwrap_or(false);
        for ev in stream.finish(ok) {
            final_result = Some(ev.payload.clone());
            send(ev).await;
        }
    }
    if stopped {
        return Outcome::new(RunStatus::Stopped, json!({"reason": "stopped by request", "partial_result": final_result}));
    }
    let usage_limit = if spec.budgeted {
        None
    } else {
        final_result.as_ref().and_then(result_usage_limit)
    };
    if let Some(l) = &usage_limit {
        tracing::warn!(agent = %spec.agent, resets_at = ?l.resets_at, "the agent hit this machine's usage limit");
    }
    let signed_out = if spec.budgeted || worked {
        None
    } else {
        signed_out_in(spec.agent, final_result.as_ref(), &stderr_tail, &raw_tail)
    };
    let mut outcome = outcome_of(exit_status, final_result, &stderr_tail, &send).await;
    if outcome.status == RunStatus::Failed && !spec.budgeted {
        outcome.usage_limit = usage_limit;
        if let Some(msg) = signed_out {
            tracing::warn!(agent = %spec.agent, "the agent's sign-in on this machine has expired");
            outcome.signed_out = Some(msg);
        }
    }
    outcome
}

/// The agent's words saying its sign-in expired, looked for in its result, its errors and
/// what it printed.
fn signed_out_in(agent: sidefleet_core::Agent, result: Option<&Value>, stderr: &[String], raw: &[String]) -> Option<String> {
    let mut text = String::new();
    if let Some(r) = result {
        for k in ["result", "error", "message"] {
            if let Some(s) = r.get(k).and_then(Value::as_str) {
                text.push_str(s);
                text.push('\n');
            }
        }
    }
    text.push_str(&stderr.join("\n"));
    text.push('\n');
    text.push_str(&raw.join("\n"));
    sidefleet_core::auth_failure(agent, &text)
}

async fn outcome_of<F, Fut>(
    exit_status: std::io::Result<std::process::ExitStatus>,
    final_result: Option<Value>,
    stderr_tail: &[String],
    send: &F,
) -> Outcome
where
    F: Fn(NewEvent) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    match (exit_status, final_result) {
        (Ok(st), Some(res)) if st.success() => {
            let is_error = res.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            if is_error {
                Outcome::new(RunStatus::Failed, json!({"error": "agent reported an error", "result": res}))
            } else {
                Outcome::new(RunStatus::Succeeded, res)
            }
        }
        (Ok(st), res) => {
            let msg = format!("agent exited with {st}");
            send(NewEvent { kind: "error".into(), payload: json!({"message": msg}) }).await;
            Outcome::new(RunStatus::Failed, json!({"error": msg, "stderr": stderr_tail.join("\n"), "result": res}))
        }
        (Err(e), _) => {
            let msg = format!("could not wait for agent: {e}");
            Outcome::new(RunStatus::Failed, json!({"error": msg}))
        }
    }
}

async fn kill_group<F, Fut>(pid: i32, send: &F)
where
    F: Fn(NewEvent) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    if pid <= 0 {
        return;
    }
    let pg = Pid::from_raw(pid);
    let _ = killpg(pg, Signal::SIGTERM);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // Escalate if anything in the group is still alive.
    let still_alive = nix::sys::signal::killpg(pg, None).is_ok();
    let signal = if still_alive {
        let _ = killpg(pg, Signal::SIGKILL);
        "SIGKILL"
    } else {
        "SIGTERM"
    };
    send(NewEvent { kind: "stopped".into(), payload: json!({"signal": signal, "pid": pid}) }).await;
}

/// True when any process in the group is still alive.
pub fn process_group_alive(pid: i32) -> bool {
    nix::sys::signal::killpg(Pid::from_raw(pid), None).is_ok()
}
