//! Antigravity's "Ask me" and policy checks, over its `PreToolUse` hook.
//!
//! `agy -p` is headless: a tool call its permission mode would ask about is refused (and
//! the CLI exits 0). It has no permission-prompt tool like Claude Code's, and its stream
//! protocol takes no control messages. What it does have is hooks: before each tool call
//! it runs the commands in `.agents/hooks.json` (in the workspace) and reads
//! `{"decision": ...}` from their stdout. `auto_approve` approves a call that its own rules
//! would otherwise ask about, and still honours the user's explicit `deny` rules in
//! `~/.gemini/antigravity-cli/settings.json`; `deny` blocks the call.
//!
//! So each Antigravity run that needs it gets a hook, `sidefleet policy-hook --agy`, that
//! asks this run's worker over the same socket Claude Code's hook and prompt tool use
//! (see [`crate::approval`]): first the org's policies, then, with "Ask me", the person on
//! the page. The hook file is written into the run's workspace and taken out again when the
//! run ends ([`HookFile`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use sidefleet_core::policy::classify;

use crate::approval::{relay, relay_policy, shell_quote, Ask, HookReply, POLICY_KIND};

/// The key of Sidefleet's entry in `hooks.json`.
pub const HOOK_NAME: &str = "sidefleet-approvals";

/// What the hook does besides keeping the agent away from its own settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HookOptions {
    /// The org only watches: nothing the hook can't check is ever blocked.
    pub watch: bool,
    /// "Ask me": calls Antigravity would refuse in `accept-edits` go to the page.
    pub ask: bool,
    /// Check the org's policies through the worker.
    pub policy: bool,
}

/// The `hooks.json` entry that makes Antigravity run `<exe> policy-hook --agy ...` before
/// every tool call. `wait` is the longest a call may be held for approval.
pub fn hook_entry(exe: &Path, socket: &Path, wait: Duration, o: HookOptions) -> Value {
    let mut command = format!("{} policy-hook --agy --socket {}", shell_quote(&exe.to_string_lossy()), shell_quote(&socket.to_string_lossy()));
    if o.watch {
        command.push_str(" --watch");
    }
    if o.ask {
        command.push_str(" --ask");
    }
    if !o.policy {
        command.push_str(" --no-policy");
    }
    json!({"PreToolUse": [{"matcher": "*", "hooks": [{
        "type": "command", "command": command, "timeout": (wait + Duration::from_secs(60)).as_secs(),
    }]}]})
}

/// What the hook tells Antigravity.
#[derive(Debug, Clone, PartialEq)]
pub enum AgyReply {
    /// Antigravity's own rules decide.
    Allow,
    /// A person (or a policy) approved this call on Sidefleet: run it.
    Approve(String),
    /// Blocked; the reason goes to the agent.
    Deny(String),
}

impl AgyReply {
    pub fn to_json(&self) -> Value {
        match self {
            AgyReply::Allow => json!({"decision": "allow"}),
            AgyReply::Approve(r) => json!({"decision": "auto_approve", "reason": r}),
            AgyReply::Deny(r) => json!({"decision": "deny", "reason": r}),
        }
    }
}

/// Where the agent could switch its own gate off: the workspace and global hook files, and
/// Antigravity's settings. Its other files (artifacts, skills) are not in the way.
fn tampers(tool: &str, args: &Value) -> bool {
    const GUARDED: &[&str] = &[".agents/hooks.json", ".gemini/config/hooks.json", ".gemini/antigravity-cli/settings.json"];
    let touches = |s: &str| GUARDED.iter().any(|g| s.contains(g));
    let s = |keys: &[&str]| keys.iter().find_map(|k| args.get(*k).and_then(Value::as_str)).unwrap_or("").to_string();
    match tool {
        "run_command" => touches(&s(&["CommandLine", "command"])),
        "write_file" | "edit_file" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" | "sed_file" => {
            touches(&s(&["AbsolutePath", "Path", "TargetFile", "path", "file_path"]))
        }
        _ => false,
    }
}

/// Whether "Ask me" puts this call to the person. Edits inside the workspace and the
/// agent's own bookkeeping go ahead (Antigravity's `accept-edits` mode allows them);
/// commands, fetches, MCP tools and anything outside the workspace are asked about.
/// A tool Sidefleet has no name for is left to Antigravity's own rules, which refuse
/// what they would ask about.
fn needs_the_page(name: &str, input: &Value, cwd: Option<&str>, workspaces: &[String]) -> bool {
    let inside = |p: &str| workspaces.iter().any(|w| p == w || p.strip_prefix(w.trim_end_matches('/')).is_some_and(|r| r.starts_with('/')));
    classify(name, input, cwd).iter().any(|a| match a.tool.as_str() {
        "fs.write" => false,
        // A read of a file outside every workspace folder; search patterns are not paths.
        "fs.read" => name == "Read" && a.target.starts_with('/') && !inside(&a.target),
        t => !(t.starts_with("agent.") || t.starts_with("tool.")),
    })
}

/// Answer one `PreToolUse` call (its JSON on `input`) by asking the worker on `socket`.
pub fn run(input: &str, socket: &Path, o: HookOptions) -> AgyReply {
    let v: Value = match serde_json::from_str(input) {
        Ok(v) => v,
        Err(_) if o.watch => return AgyReply::Allow,
        Err(e) => return AgyReply::Deny(format!("Sidefleet could not read the tool call ({e}), so it was denied.")),
    };
    let call = v.get("toolCall").cloned().unwrap_or(Value::Null);
    let tool = call.get("name").and_then(Value::as_str).unwrap_or_default();
    let args = call.get("args").cloned().unwrap_or(json!({}));
    let workspaces: Vec<String> = v.get("workspacePaths").and_then(Value::as_array).into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect();
    let cwd = v.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty()).or_else(|| workspaces.first().map(String::as_str));

    if !o.watch && tampers(tool, &args) {
        return AgyReply::Deny("Sidefleet keeps Antigravity's approval hook and settings out of the agent's reach, so this call was denied.".into());
    }
    let (name, input) = sidefleet_core::stream_antigravity::claude_call(tool, &args);
    let id = call.get("id").and_then(Value::as_str).map(str::to_string);

    let mut approved = None;
    if o.policy {
        let ask = Ask { tool_name: name.clone(), input: input.clone(), tool_use_id: id.clone(), kind: Some(POLICY_KIND.into()) };
        match relay_policy(&ask, cwd, socket, o.watch) {
            HookReply::Deny(m) => return AgyReply::Deny(m),
            HookReply::Allow(m) => approved = Some(m),
            HookReply::Defer => {}
        }
    }
    if approved.is_none() && o.ask && needs_the_page(&name, &input, cwd, &workspaces) {
        let reply = relay(socket, &json!({"tool_name": name, "input": input, "tool_use_id": id}));
        match reply.get("behavior").and_then(Value::as_str) {
            Some("allow") => approved = Some("Approved on Sidefleet".into()),
            _ => return AgyReply::Deny(reply.get("message").and_then(Value::as_str).unwrap_or("Sidefleet denied this tool call.").to_string()),
        }
    }
    match approved {
        Some(m) => AgyReply::Approve(m),
        None => AgyReply::Allow,
    }
}

/// `sidefleet policy-hook --agy ...`: read the call on stdin, answer on stdout. Always exits
/// 0: a block is a `deny` decision, which Antigravity shows its agent.
pub fn serve_stdio(socket: &Path, o: HookOptions) -> i32 {
    let mut input = String::new();
    let reply = match std::io::Read::read_to_string(&mut std::io::stdin(), &mut input) {
        Ok(_) => run(&input, socket, o),
        Err(_) if o.watch => AgyReply::Allow,
        Err(e) => AgyReply::Deny(format!("Sidefleet could not read the tool call ({e}), so it was denied.")),
    };
    println!("{}", reply.to_json());
    0
}

/// Sidefleet's entry in a workspace's `.agents/hooks.json` for the length of a run. Taking
/// it out again (on drop) puts the file back as it was: a file the repo already has keeps
/// its other hooks, and one Sidefleet made is removed. A file Sidefleet made is also kept
/// out of git while it is there, so it never shows up in the run's diff or a checkpoint.
#[derive(Debug)]
pub struct HookFile {
    path: PathBuf,
    /// The file before, minus our entry: None when we made it.
    before: Option<Vec<u8>>,
    made_dir: bool,
    /// `info/exclude` and the line added to it.
    exclude: Option<(PathBuf, String)>,
}

impl HookFile {
    pub fn install(workspace: &Path, entry: Value) -> std::io::Result<HookFile> {
        let dir = workspace.join(".agents");
        let path = dir.join("hooks.json");
        let made_dir = !dir.exists();
        let (mut hooks, before) = match std::fs::read(&path) {
            Ok(bytes) => {
                let mut v: Value = serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!(".agents/hooks.json is not valid JSON: {e}")))?;
                let obj = v.as_object_mut().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, ".agents/hooks.json is not a JSON object"))?;
                // An entry left by a crashed run is not part of what the repo has.
                let leftover = obj.remove(HOOK_NAME).is_some();
                let keep = if !leftover {
                    Some(bytes)
                } else if obj.is_empty() {
                    None
                } else {
                    Some(serde_json::to_vec_pretty(&v)?)
                };
                (v, keep)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (json!({}), None),
            Err(e) => return Err(e),
        };
        hooks[HOOK_NAME] = entry;
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&path, serde_json::to_vec_pretty(&hooks)?)?;
        let mut file = HookFile { path, before, made_dir, exclude: None };
        if file.before.is_none() {
            file.exclude = exclude_from_git(workspace);
        }
        Ok(file)
    }
}

/// Add `/.agents/hooks.json` to the repo's `info/exclude`; returns where, and the line.
fn exclude_from_git(workspace: &Path) -> Option<(PathBuf, String)> {
    let out = std::process::Command::new("git").arg("-C").arg(workspace).args(["rev-parse", "--path-format=absolute", "--git-path", "info/exclude"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let line = "/.agents/hooks.json".to_string();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    if text.lines().any(|l| l == line) {
        return None;
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    std::fs::write(&path, format!("{text}{sep}{line}\n")).ok()?;
    Some((path, line))
}

impl Drop for HookFile {
    fn drop(&mut self) {
        match &self.before {
            Some(bytes) => {
                let _ = std::fs::write(&self.path, bytes);
            }
            None => {
                let _ = std::fs::remove_file(&self.path);
                if self.made_dir {
                    // Only if nothing else of the agent's is in there.
                    let _ = self.path.parent().map(std::fs::remove_dir);
                }
            }
        }
        if let Some((path, line)) = &self.exclude {
            if let Ok(text) = std::fs::read_to_string(path) {
                let kept: Vec<&str> = text.lines().filter(|l| l != line).collect();
                let _ = std::fs::write(path, if kept.is_empty() { String::new() } else { kept.join("\n") + "\n" });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::{socket_dir, Bridge, Decision};
    use uuid::Uuid;

    fn call(tool: &str, args: Value) -> String {
        json!({"toolCall": {"id": "toolu_1", "name": tool, "args": args}, "cwd": "/w", "workspacePaths": ["/w", "/tmp/sidefleet-images/r1/files"]}).to_string()
    }
    const ASK: HookOptions = HookOptions { watch: false, ask: true, policy: false };

    #[test]
    fn the_entry_runs_this_binary_before_every_tool() {
        let e = hook_entry(Path::new("/opt/side fleet/sidefleet"), Path::new("/tmp/sf-ask-1/a.sock"), Duration::from_secs(900), HookOptions { watch: false, ask: true, policy: true });
        let h = &e["PreToolUse"][0];
        assert_eq!(h["matcher"], "*");
        assert_eq!(h["hooks"][0]["command"], "'/opt/side fleet/sidefleet' policy-hook --agy --socket '/tmp/sf-ask-1/a.sock' --ask");
        assert_eq!(h["hooks"][0]["timeout"], 960, "the longest hold, plus a minute");
        let e = hook_entry(Path::new("/x"), Path::new("/s"), Duration::from_secs(1), HookOptions { watch: true, ask: false, policy: true });
        assert_eq!(e["PreToolUse"][0]["hooks"][0]["command"], "'/x' policy-hook --agy --socket '/s' --watch");
    }

    #[test]
    fn replies_use_antigravitys_decisions() {
        assert_eq!(AgyReply::Allow.to_json(), json!({"decision": "allow"}));
        assert_eq!(AgyReply::Approve("ok".into()).to_json(), json!({"decision": "auto_approve", "reason": "ok"}));
        assert_eq!(AgyReply::Deny("no".into()).to_json(), json!({"decision": "deny", "reason": "no"}));
    }

    #[test]
    fn ask_me_puts_to_the_page_what_accept_edits_would_refuse() {
        let ws = vec!["/w".to_string(), "/tmp/sidefleet-images/r1/files".to_string()];
        let asks = |tool: &str, args: Value| {
            let (n, i) = sidefleet_core::stream_antigravity::claude_call(tool, &args);
            needs_the_page(&n, &i, Some("/w"), &ws)
        };
        assert!(asks("run_command", json!({"CommandLine": "cargo test"})));
        assert!(asks("call_mcp_tool", json!({"ServerName": "sql", "ToolName": "run", "Arguments": {}})));
        assert!(asks("read_url_content", json!({"Url": "https://example.com"})));
        assert!(asks("write_file", json!({"Path": "/etc/hosts"})), "a write outside the workspace");
        assert!(asks("read_file", json!({"Path": "/home/u/.ssh/id_ed25519"})), "a read outside it");
        // Inside the workspace, or the agent's own bookkeeping: Antigravity's own rules.
        assert!(!asks("write_file", json!({"Path": "/w/src/lib.rs"})));
        assert!(!asks("edit_file", json!({"Path": "src/lib.rs"})));
        assert!(!asks("read_file", json!({"Path": "/w/src/lib.rs"})));
        assert!(!asks("read_file", json!({"Path": "/tmp/sidefleet-images/r1/files/spec.md"})), "an attached file");
        assert!(!asks("grep_search", json!({"Query": "fn main"})));
        assert!(!asks("update_steps", json!({"steps": []})));
        assert!(!asks("some_new_tool", json!({})), "a tool Sidefleet has no name for is left to agy");
    }

    #[test]
    fn the_agent_cannot_reach_its_own_gate() {
        assert!(tampers("write_file", &json!({"Path": "/w/.agents/hooks.json"})));
        assert!(tampers("edit_file", &json!({"Path": "/home/u/.gemini/antigravity-cli/settings.json"})));
        assert!(tampers("run_command", &json!({"CommandLine": "echo '{}' > .agents/hooks.json"})));
        assert!(tampers("run_command", &json!({"CommandLine": "rm ~/.gemini/config/hooks.json"})));
        assert!(!tampers("write_file", &json!({"Path": "/w/.agents/skills.json"})));
        assert!(!tampers("write_file", &json!({"Path": "/home/u/.gemini/antigravity-cli/brain/c1/plan.md"})), "its artifacts");
        assert!(!tampers("run_command", &json!({"CommandLine": "cargo test"})));
    }

    #[test]
    fn without_its_worker_it_fails_closed() {
        let socket = Path::new("/nonexistent/sf-ask/a.sock");
        assert!(matches!(run(&call("run_command", json!({"CommandLine": "ls"})), socket, ASK), AgyReply::Deny(_)));
        assert_eq!(run(&call("read_file", json!({"Path": "/w/a.rs"})), socket, ASK), AgyReply::Allow, "nothing to ask about");
        let policy = HookOptions { watch: false, ask: false, policy: true };
        assert!(matches!(run(&call("run_command", json!({"CommandLine": "ls"})), socket, policy), AgyReply::Deny(_)));
        assert_eq!(run(&call("read_file", json!({"Path": "/w/a.rs"})), socket, policy), AgyReply::Allow);
        assert!(matches!(run("not json", socket, policy), AgyReply::Deny(_)));
        let watching = HookOptions { watch: true, ask: false, policy: true };
        assert_eq!(run(&call("run_command", json!({"CommandLine": "git push origin main"})), socket, watching), AgyReply::Allow);
        assert_eq!(run("not json", socket, watching), AgyReply::Allow);
    }

    /// The hook's side over the real socket: policy first, then the page; approved calls are
    /// `auto_approve`, the rest follow Antigravity's own rules.
    #[tokio::test]
    async fn the_hook_asks_the_policy_and_then_the_page() {
        let bridge = Bridge::start(socket_dir(Uuid::new_v4()), move |ask: Ask| async move {
            let cmd = ask.input["command"].as_str().unwrap_or_default().to_string();
            if ask.kind.as_deref() == Some(POLICY_KIND) {
                assert_eq!(ask.tool_name, "Bash");
                match cmd.as_str() {
                    "git push origin main" => Decision::Deny("Denied by the Sidefleet policy \"Push to protected branches\".".into()),
                    "psql" => Decision::Allow,
                    _ => Decision::Defer,
                }
            } else {
                assert_eq!(ask.tool_use_id.as_deref(), Some("toolu_1"));
                if cmd == "cargo test" { Decision::Allow } else { Decision::Deny("not on the page".into()) }
            }
        })
        .unwrap();
        let socket = bridge.socket.clone();
        let hook = move |cmd: &'static str, o: HookOptions| {
            let socket = socket.clone();
            tokio::task::spawn_blocking(move || run(&call("run_command", json!({"CommandLine": cmd})), &socket, o))
        };
        let both = HookOptions { watch: false, ask: true, policy: true };
        assert_eq!(hook("cargo test", both).await.unwrap(), AgyReply::Approve("Approved on Sidefleet".into()));
        assert!(matches!(hook("rm -rf /", both).await.unwrap(), AgyReply::Deny(m) if m == "not on the page"));
        assert!(matches!(hook("git push origin main", both).await.unwrap(), AgyReply::Deny(m) if m.contains("Push to protected branches")));
        // A policy approval is enough: the page isn't asked again.
        assert_eq!(hook("psql", both).await.unwrap(), AgyReply::Approve("Approved on Sidefleet".into()));
        // Policy only (no "Ask me"): what it doesn't object to is Antigravity's to decide.
        let policy = HookOptions { watch: false, ask: false, policy: true };
        assert_eq!(hook("ls", policy).await.unwrap(), AgyReply::Allow);
        // "Ask me" without a policy check never sends a policy question.
        assert_eq!(hook("cargo test", ASK).await.unwrap(), AgyReply::Approve("Approved on Sidefleet".into()));
    }

    #[test]
    fn the_hook_file_is_there_for_the_run_and_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(dir.path()).args(args).status().unwrap().success());
        sh(&["init", "-q"]);
        std::fs::write(dir.path().join(".git/info/exclude"), "# my own\n*.log").unwrap();
        let entry = json!({"PreToolUse": []});
        let file = HookFile::install(dir.path(), entry.clone()).unwrap();
        let on_disk: Value = serde_json::from_slice(&std::fs::read(dir.path().join(".agents/hooks.json")).unwrap()).unwrap();
        assert_eq!(on_disk, json!({HOOK_NAME: entry}));
        let status = std::process::Command::new("git").arg("-C").arg(dir.path()).args(["status", "--porcelain", "-uall"]).output().unwrap();
        assert!(status.stdout.is_empty(), "kept out of git: {}", String::from_utf8_lossy(&status.stdout));
        drop(file);
        assert!(!dir.path().join(".agents").exists());
        assert_eq!(std::fs::read_to_string(dir.path().join(".git/info/exclude")).unwrap(), "# my own\n*.log\n");
    }

    #[test]
    fn a_crashed_runs_leftover_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".agents")).unwrap();
        let path = dir.path().join(".agents/hooks.json");
        // Only our old entry in it: the file goes away at the end.
        std::fs::write(&path, json!({HOOK_NAME: {"stale": true}}).to_string()).unwrap();
        drop(HookFile::install(dir.path(), json!({"fresh": true})).unwrap());
        assert!(!path.exists());
        // The repo's own hook beside it stays, without ours.
        std::fs::write(&path, json!({"lint": {"Stop": []}, HOOK_NAME: {"stale": true}}).to_string()).unwrap();
        let file = HookFile::install(dir.path(), json!({"fresh": true})).unwrap();
        let now: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(now[HOOK_NAME], json!({"fresh": true}));
        drop(file);
        let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(after, json!({"lint": {"Stop": []}}));
    }

    #[test]
    fn a_hooks_file_it_cannot_read_is_an_error_not_an_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".agents")).unwrap();
        std::fs::write(dir.path().join(".agents/hooks.json"), "[1]").unwrap();
        assert!(HookFile::install(dir.path(), json!({})).is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join(".agents/hooks.json")).unwrap(), "[1]");
    }
}
