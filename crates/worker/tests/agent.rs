//! Executor tests against fake agent scripts (tests/fixtures) that print each
//! agent's output format: Claude Code stream-json, Codex, opencode and Antigravity JSON lines.

use std::path::PathBuf;
use std::time::Duration;

use sidefleet_core::{Agent, NewEvent, RunStatus};
use sidefleet_worker::agent::{execute, process_group_alive, AgentSpec};
use tokio::sync::{mpsc, watch};

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .to_string_lossy()
        .to_string()
}

fn fake_bin() -> String {
    fixture("fake_claude.sh")
}

fn spec(task: &str) -> AgentSpec {
    AgentSpec {
        agent: Agent::Claude,
        bin: fake_bin(),
        task: task.into(),
        model: "claude-sonnet-5-5".into(),
        effort: None,
        cwd: std::env::temp_dir(),
        permission_mode: "acceptEdits".into(),
        max_turns: None,
        extra_args: vec![],
        resume_session_id: None,
        images: vec![],
        files: vec![],
        approval: None,
        policy_hook: None,
        mcp_exe: None,
    }
}

async fn drain(mut rx: mpsc::Receiver<NewEvent>) -> Vec<NewEvent> {
    let mut out = Vec::new();
    while let Some(e) = rx.recv().await {
        out.push(e);
    }
    out
}

#[tokio::test]
async fn success_path_maps_events_in_order_and_redacts() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec("summarise"), tx, stop_rx), drain(rx));

    assert_eq!(outcome.status, RunStatus::Succeeded);
    assert!(outcome.result["result"].as_str().unwrap().starts_with("Done: one untracked file"));
    assert_eq!(outcome.result["total_cost_usd"], 0.0042);

    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"stderr"), "{kinds:?}");
    let ordered: Vec<&str> = kinds.iter().copied().filter(|k| *k != "stderr").collect();
    assert_eq!(
        ordered,
        vec![
            "started", "agent_init", "assistant_text", "tool_use", "tool_result",
            "assistant_live", "assistant_live", "assistant_live", "assistant_text", "assistant_live", "result"
        ]
    );
    let live: Vec<&str> = events.iter().filter(|e| e.kind == "assistant_live").map(|e| e.payload["text"].as_str().unwrap()).collect();
    assert_eq!(live, ["The working ", "The working tree has ", "The working tree has one untracked ", ""]);
    let events: Vec<&NewEvent> = events.iter().filter(|e| e.kind != "stderr" && e.kind != "assistant_live").collect();
    let all = serde_json::to_string(&events).unwrap();
    assert!(!all.contains("ghp_abc"), "tool input token leaked: {all}");
    assert!(!all.contains("supersecretvalue99"), "tool result secret leaked: {all}");
    assert!(!all.contains("abcdefghijklmnop"), "stderr token leaked: {all}");
    assert!(all.contains("git status --short"));
    assert_eq!(events[3].payload["summary"], "export GITHUB_TOKEN=[REDACTED] && git status --short");
    assert_eq!(events[1].payload["model"], "claude-sonnet-5-5");
    assert!(events[0].payload["command"].as_str().unwrap().contains("--output-format stream-json --verbose --include-partial-messages --model claude-sonnet-5-5 --permission-mode acceptEdits"));
    assert!(!events[0].payload["command"].as_str().unwrap().contains("summarise"), "task must not be echoed in the command");
}

#[tokio::test]
async fn stop_kills_the_whole_process_group() {
    let (tx, mut rx) = mpsc::channel(64);
    let (stop_tx, stop_rx) = watch::channel(false);
    let exec = tokio::spawn(execute(spec("slow task"), tx, stop_rx));

    // Wait until the agent is clearly running (it has emitted its tool call).
    let mut pid = 0;
    let mut seen = Vec::new();
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("event").expect("open");
        if ev.kind == "started" {
            pid = ev.payload["pid"].as_i64().unwrap() as i32;
        }
        seen.push(ev.kind.clone());
        if seen.contains(&"tool_result".to_string()) {
            break;
        }
    }
    assert!(pid > 0);
    assert!(process_group_alive(pid), "agent group should be alive before stop");

    let t0 = std::time::Instant::now();
    stop_tx.send(true).unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(10), exec).await.expect("stops promptly").unwrap();
    assert_eq!(outcome.status, RunStatus::Stopped);
    assert!(t0.elapsed() < Duration::from_secs(5), "took {:?}", t0.elapsed());

    let rest = drain(rx).await;
    assert!(rest.iter().any(|e| e.kind == "stopped"), "{rest:?}");
    // The script's background `sleep 300` child must be gone too.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!process_group_alive(pid), "process group still alive after stop");
}

#[tokio::test]
async fn non_zero_exit_without_result_is_failed() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec("please fail"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert!(outcome.result["error"].as_str().unwrap().contains("exited with"));
    assert!(outcome.result["stderr"].as_str().unwrap().contains("simulated crash"));
    assert!(events.iter().any(|e| e.kind == "error"));
}

#[tokio::test]
async fn agent_error_result_is_failed() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec("error-result"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert_eq!(outcome.result["result"]["subtype"], "error_max_turns");
    let last_stdout = events.iter().rev().find(|e| e.kind != "stderr").unwrap();
    assert_eq!(last_stdout.kind, "result");
}

#[test]
fn resume_adds_the_resume_flag() {
    let mut s = spec("continue");
    assert!(!s.args().iter().any(|a| a == "--resume"));
    s.resume_session_id = Some("sess-123".into());
    let a = s.args();
    let i = a.iter().position(|x| x == "--resume").expect("--resume present");
    assert_eq!(a[i + 1], "sess-123");
    assert!(s.display_command().contains("--resume sess-123"));
}

#[test]
fn effort_reaches_each_agent() {
    let mut s = spec("think hard");
    assert!(!s.args().iter().any(|a| a == "--effort"), "the agent's default when unset");
    s.effort = Some("max".into());
    let a = s.args();
    assert_eq!(a[a.iter().position(|x| x == "--effort").expect("--effort") + 1], "max");
    assert_eq!(a[1], "think hard");
    // Ultracode: xhigh plus the keyword; ultrathink: only the keyword.
    s.effort = Some("ultracode".into());
    let a = s.args();
    assert_eq!(a[a.iter().position(|x| x == "--effort").unwrap() + 1], "xhigh");
    assert_eq!(a[1], "think hard\n\nultracode");
    s.effort = Some("ultrathink".into());
    let a = s.args();
    assert!(!a.iter().any(|x| x == "--effort"));
    assert_eq!(a[1], "think hard\n\nultrathink");

    let mut s = agent_spec(Agent::Codex, "do it");
    s.effort = Some("high".into());
    let a = s.args();
    let i = a.iter().position(|x| x == "model_reasoning_effort=\"high\"").expect("reasoning effort");
    assert_eq!(a[i - 1], "-c");
    assert!(i < a.iter().position(|x| x == "--").unwrap());
}

#[test]
fn attached_images_reach_each_agent() {
    let img = std::path::PathBuf::from("/tmp/sidefleet-images/r1/image-1.png");
    let mut s = spec("what is wrong here?");
    s.images = vec![img.clone()];
    // Claude Code: told where the image is, and allowed to read that folder.
    let a = s.args();
    assert!(a[1].starts_with("what is wrong here?") && a[1].contains("/tmp/sidefleet-images/r1/image-1.png"), "{}", a[1]);
    assert!(a.contains(&"--add-dir=/tmp/sidefleet-images/r1".to_string()));
    assert!(s.display_command().contains("-p <task>"), "{}", s.display_command());

    let mut s = agent_spec(Agent::Codex, "what is wrong here?");
    s.images = vec![img.clone()];
    let a = s.args();
    let flag = a.iter().position(|x| x == "--image=/tmp/sidefleet-images/r1/image-1.png").expect("--image");
    assert!(flag < a.iter().position(|x| x == "--").unwrap());
    assert_eq!(a.last().unwrap(), "what is wrong here?");

    let mut s = agent_spec(Agent::Opencode, "what is wrong here?");
    s.images = vec![img.clone()];
    assert!(s.args().contains(&"--file=/tmp/sidefleet-images/r1/image-1.png".to_string()));
    assert_eq!(s.stdin(), Some("what is wrong here?"));

    // Antigravity: told where the image is, and the folder added to its workspace.
    let mut s = agent_spec(Agent::Antigravity, "what is wrong here?");
    s.images = vec![img];
    let a = s.args();
    assert!(a[1].starts_with("what is wrong here?") && a[1].contains("attached an image") && a[1].contains("/tmp/sidefleet-images/r1/image-1.png"), "{}", a[1]);
    assert!(a.contains(&"--add-dir=/tmp/sidefleet-images/r1".to_string()));
    assert_eq!(s.stdin(), None);
}

#[test]
fn attached_files_reach_each_agent() {
    let f = std::path::PathBuf::from("/tmp/sidefleet-images/r1/files/notes.md");
    let mut s = spec("follow these notes");
    s.files = vec![f.clone()];
    // Claude Code: told where the file is, and allowed to read that folder.
    let a = s.args();
    assert!(a[1].starts_with("follow these notes") && a[1].contains("attached a file") && a[1].contains("/tmp/sidefleet-images/r1/files/notes.md"), "{}", a[1]);
    assert!(a.contains(&"--add-dir=/tmp/sidefleet-images/r1/files".to_string()));

    // Codex has no file flag: the path goes in the task, after `--`.
    let mut s = agent_spec(Agent::Codex, "follow these notes");
    s.files = vec![f.clone()];
    let a = s.args();
    assert!(!a.iter().any(|x| x.starts_with("--image")));
    let task = a.last().unwrap();
    assert!(task.starts_with("follow these notes") && task.contains("/tmp/sidefleet-images/r1/files/notes.md") && !task.contains("Read tool"), "{task}");

    let mut s = agent_spec(Agent::Opencode, "follow these notes");
    s.files = vec![f.clone()];
    assert!(s.args().contains(&"--file=/tmp/sidefleet-images/r1/files/notes.md".to_string()));
    assert_eq!(s.stdin(), Some("follow these notes"));

    let mut s = agent_spec(Agent::Antigravity, "follow these notes");
    s.files = vec![f];
    let a = s.args();
    assert!(a[1].contains("attached a file") && a[1].contains("/tmp/sidefleet-images/r1/files/notes.md") && !a[1].contains("Read tool"), "{}", a[1]);
    assert!(a.contains(&"--add-dir=/tmp/sidefleet-images/r1/files".to_string()));
}

#[tokio::test]
async fn missing_binary_is_failed_not_a_panic() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = spec("x");
    s.bin = "/nonexistent/claude".into();
    let (outcome, events) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert_eq!(events[0].kind, "error");
}

fn agent_spec(agent: Agent, task: &str) -> AgentSpec {
    let bin = match agent {
        Agent::Claude => fake_bin(),
        Agent::Codex => fixture("fake_codex.sh"),
        Agent::Opencode => fixture("fake_opencode.sh"),
        Agent::Antigravity => fixture("fake_agy.sh"),
    };
    AgentSpec { agent, bin, model: String::new(), ..spec(task) }
}

fn kinds(events: &[NewEvent]) -> Vec<&str> {
    events.iter().map(|e| e.kind.as_str()).filter(|k| *k != "stderr").collect()
}

#[tokio::test]
async fn codex_runs_map_to_the_same_events() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(agent_spec(Agent::Codex, "--help me fix it"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded, "{outcome:?}");
    assert_eq!(
        kinds(&events),
        vec!["started", "agent_init", "assistant_thinking", "tool_use", "tool_result", "assistant_text", "result"]
    );
    // A task that looks like a flag still reaches the agent as the prompt.
    assert_eq!(outcome.result["result"], "task=--help me fix it");
    assert_eq!(outcome.result["session_id"], "fake-thread");
    assert_eq!(events[3].payload["name"], "Bash");
    assert_eq!(events[3].payload["summary"], "git status --short");
    let all = serde_json::to_string(&events).unwrap();
    assert!(!all.contains("supersecretvalue99"), "{all}");
}

#[tokio::test]
async fn codex_resume_passes_the_session() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Codex, "and now the tests");
    s.resume_session_id = Some("thread-42".into());
    let (outcome, _) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded);
    assert_eq!(outcome.result["session_id"], "thread-42");
    assert_eq!(outcome.result["result"], "task=and now the tests");
}

#[tokio::test]
async fn codex_failure_is_failed_with_the_reason() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(agent_spec(Agent::Codex, "please fail"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    let r = events.iter().find(|e| e.kind == "result").expect("result event");
    assert_eq!(r.payload["is_error"], true);
    assert_eq!(r.payload["result"], "simulated model error");
}

#[test]
fn codex_args_map_permissions_onto_the_sandbox() {
    let mut s = agent_spec(Agent::Codex, "do it");
    s.model = "gpt-fake".into();
    let a = s.args().join(" ");
    assert!(a.starts_with("exec --json --skip-git-repo-check -c sandbox_mode=\"workspace-write\" -m gpt-fake -- do it"), "{a}");
    s.permission_mode = "plan".into();
    assert!(s.args().join(" ").contains("sandbox_mode=\"read-only\""));
    s.permission_mode = "bypassPermissions".into();
    assert!(s.args().contains(&"--dangerously-bypass-approvals-and-sandbox".to_string()));
    s.resume_session_id = Some("t1".into());
    let a = s.args();
    assert_eq!(&a[..2], &["exec", "resume"]);
    assert_eq!(&a[a.len() - 3..], &["--", "t1", "do it"]);
    assert!(!s.display_command().contains("do it"), "task must not be echoed");
}

#[tokio::test]
async fn opencode_gets_the_task_on_stdin_and_permissions_in_its_env() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Opencode, "fix the \"flaky\" test");
    s.model = "openrouter/moonshotai/kimi-k2".into();
    let (outcome, events) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded, "{outcome:?}");
    assert_eq!(kinds(&events), vec!["started", "agent_init", "tool_use", "tool_result", "assistant_text", "result"]);
    assert_eq!(outcome.result["result"], r#"task=fix the "flaky" test perm={"bash":"deny"}"#);
    assert_eq!(outcome.result["session_id"], "ses_fakeNew");
    assert_eq!(outcome.result["num_turns"], 2);
    assert_eq!(outcome.result["total_cost_usd"], 0.003);
    let cmd = events[0].payload["command"].as_str().unwrap();
    assert!(cmd.ends_with("run --format json --model openrouter/moonshotai/kimi-k2 < <task>"), "{cmd}");
}

#[tokio::test]
async fn opencode_resume_and_read_only() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Opencode, "what changed?");
    s.resume_session_id = Some("ses_old".into());
    s.permission_mode = "plan".into();
    assert!(s.args().join(" ").contains("--session ses_old --agent plan"));
    let (outcome, _) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.result["session_id"], "ses_old");
    assert!(outcome.result["result"].as_str().unwrap().contains(r#"perm={"edit":"deny","bash":"deny","webfetch":"deny"}"#));
}

#[tokio::test]
async fn opencode_session_error_is_failed() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(agent_spec(Agent::Opencode, "please fail"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    let r = events.iter().find(|e| e.kind == "result").expect("synthesised result");
    assert_eq!(r.payload["is_error"], true);
    assert_eq!(r.payload["result"], "simulated provider error");
}

#[tokio::test]
async fn antigravity_runs_map_to_the_same_events() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Antigravity, "--help me fix \"it\"");
    s.model = "gemini-4-neon-high".into();
    let (outcome, events) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded, "{outcome:?}");
    let kinds: Vec<&str> = kinds(&events).into_iter().filter(|k| *k != "assistant_live").collect();
    assert_eq!(kinds, vec!["started", "agent_init", "tool_use", "tool_result", "assistant_text", "result"]);
    // A task that looks like a flag still reaches the agent as the prompt.
    assert_eq!(outcome.result["result"], r#"task=--help me fix "it" model=gemini-4-neon-high mode=accept-edits"#);
    assert_eq!(outcome.result["session_id"], "11111111-2222-3333-4444-555555555555");
    assert_eq!(outcome.result["context"]["used"], 9940);
    assert_eq!(events[2].payload["name"], "Bash");
    assert_eq!(events[2].payload["summary"], "git status --short");
    assert_eq!(events[3].payload["content"], "?? notes.txt\n");
    let cmd = events[0].payload["command"].as_str().unwrap();
    assert!(cmd.ends_with("fake_agy.sh -p <task> --output-format stream-json --model gemini-4-neon-high --mode accept-edits"), "{cmd}");
}

#[test]
fn antigravity_args_map_permissions_onto_its_modes() {
    let mut s = agent_spec(Agent::Antigravity, "do it");
    assert_eq!(s.args(), vec!["-p", "do it", "--output-format", "stream-json", "--mode", "accept-edits"]);
    s.permission_mode = "ask".into();
    assert!(s.args().windows(2).any(|w| w == ["--mode", "accept-edits"]), "Ask me still edits files on its own");
    s.permission_mode = "plan".into();
    assert!(s.args().windows(2).any(|w| w == ["--mode", "plan"]));
    s.permission_mode = "bypassPermissions".into();
    assert!(s.args().contains(&"--dangerously-skip-permissions".to_string()));
    s.permission_mode = "default".into();
    assert!(!s.args().iter().any(|a| a == "--mode" || a.starts_with("--dangerously")), "its own default");
    s.resume_session_id = Some("conv-1".into());
    assert!(s.args().windows(2).any(|w| w == ["--conversation", "conv-1"]));
    assert!(!s.display_command().contains("do it"), "task must not be echoed");
    assert!(s.env().is_empty());
}

#[tokio::test]
async fn antigravity_resume_and_failures() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Antigravity, "and now the tests");
    s.resume_session_id = Some("conv-42".into());
    let (outcome, _) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded);
    assert_eq!(outcome.result["session_id"], "conv-42");

    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(agent_spec(Agent::Antigravity, "please fail"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert_eq!(outcome.signed_out, None, "it got to work, so the failure is the task's");
    let r = events.iter().find(|e| e.kind == "result").expect("result event");
    assert_eq!(r.payload["is_error"], true);
    assert_eq!(r.payload["result"], "simulated model error");

    // Signed out: the machine stops taking Antigravity tasks until it is signed in again.
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, _) = tokio::join!(execute(agent_spec(Agent::Antigravity, "signed out"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert_eq!(outcome.signed_out.as_deref(), Some("authentication required"));
}

#[test]
fn every_claude_code_tool_call_goes_through_the_policy_hook() {
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/sidefleet".into(),
        socket: "/tmp/sf-ask-1/a.sock".into(),
        timeout: Duration::from_secs(600),
        watch: false,
    };
    for mode in ["acceptEdits", "bypassPermissions", "plan", "ask"] {
        let s = AgentSpec { permission_mode: mode.into(), policy_hook: Some(hook.clone()), ..spec("t") };
        let args = s.args();
        let i = args.iter().position(|a| a == "--settings").unwrap_or_else(|| panic!("--settings in {args:?}"));
        let settings: serde_json::Value = serde_json::from_str(&args[i + 1]).unwrap();
        assert_eq!(settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "'/opt/sidefleet' policy-hook --socket '/tmp/sf-ask-1/a.sock'", "{mode}");
    }
    // Codex has no hook to give it.
    let s = AgentSpec { policy_hook: Some(hook), ..agent_spec(Agent::Codex, "t") };
    assert!(!s.args().iter().any(|a| a == "--settings"));
}

#[test]
fn ask_me_relays_claude_codes_permission_prompts() {
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/sidefleet".into(),
        socket: "/tmp/sf-ask-1/a.sock".into(),
        timeout: Duration::from_secs(600),
        watch: false,
    };
    let s = AgentSpec { permission_mode: "ask".into(), approval: Some(hook), ..spec("t") };
    let args = s.args();
    let after = |flag: &str| args[args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} in {args:?}")) + 1].clone();
    assert_eq!(after("--permission-mode"), "acceptEdits", "edits go ahead on their own");
    assert_eq!(after("--permission-prompt-tool"), "mcp__sidefleet__approve");
    assert!(after("--mcp-config").contains("\"approval-mcp\",\"--socket\",\"/tmp/sf-ask-1/a.sock\""), "{args:?}");
    if std::env::var_os("MCP_TOOL_TIMEOUT").is_none() {
        assert_eq!(s.env(), vec![("MCP_TOOL_TIMEOUT", "660000".to_string())], "the prompt tool may wait as long as the person");
    }

    // Without a way to ask (no hook), it refuses like "Read & edit files".
    let s = AgentSpec { permission_mode: "ask".into(), ..spec("t") };
    assert!(!s.args().iter().any(|a| a.starts_with("--permission-prompt-tool") || a == "--mcp-config"));
    assert!(s.args().windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]));
    // Other modes are untouched.
    let s = AgentSpec { permission_mode: "plan".into(), ..spec("t") };
    assert!(s.args().windows(2).any(|w| w == ["--permission-mode", "plan"]));
    // With "Ask me" the one server also shows pages.
    let s = AgentSpec { permission_mode: "ask".into(), approval: Some(sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/sidefleet".into(), socket: "/tmp/sf-ask-1/a.sock".into(), timeout: Duration::from_secs(600), watch: false,
    }), mcp_exe: Some("/opt/sidefleet".into()), ..spec("t") };
    assert_eq!(s.args().iter().filter(|a| *a == "--mcp-config").count(), 1);
    // opencode has no prompt relay yet: "Ask me" denies its shell.
    let s = AgentSpec { permission_mode: "ask".into(), ..agent_spec(Agent::Opencode, "t") };
    assert!(s.env().contains(&("OPENCODE_PERMISSION", r#"{"bash":"deny"}"#.to_string())));
}

#[test]
fn claude_code_can_show_html_pages_in_every_mode() {
    for mode in ["acceptEdits", "plan", "bypassPermissions", "default"] {
        let s = AgentSpec { permission_mode: mode.into(), mcp_exe: Some("/opt/sidefleet".into()), ..spec("t") };
        let args = s.args();
        let after = |flag: &str| args[args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} in {args:?}")) + 1].clone();
        let config: serde_json::Value = serde_json::from_str(&after("--mcp-config")).unwrap();
        assert_eq!(config["mcpServers"]["sidefleet"]["args"], serde_json::json!(["approval-mcp"]), "{mode}: no socket, so no prompt tool");
        assert_eq!(after("--allowedTools"), "mcp__sidefleet__show_html", "{mode}");
        // The list flags end where the next flag starts.
        assert!(after("mcp__sidefleet__show_html").starts_with("--"), "{args:?}");
        assert!(!args.iter().any(|a| a == "--permission-prompt-tool"), "{mode}");
        assert!(after("--append-system-prompt").contains("show_html tool"), "{mode}");
    }
    // Without the binary there is no tool to mention.
    let args = spec("t").args();
    assert!(!args.iter().any(|a| a == "--mcp-config" || a == "--allowedTools"));
    let hint = &args[args.iter().position(|a| a == "--append-system-prompt").unwrap() + 1];
    assert!(!hint.contains("show_html"));
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    d
}

fn hook(timeout: u64, watch: bool) -> sidefleet_worker::agent::ApprovalHook {
    sidefleet_worker::agent::ApprovalHook { exe: "/opt/side fleet/sidefleet".into(), socket: "/tmp/sf-ask-1/a.sock".into(), timeout: Duration::from_secs(timeout), watch }
}

/// Headless Antigravity refuses a command it can't ask about and still says "success" with
/// nothing to show. That is a failed run, with the reason.
#[tokio::test]
async fn antigravity_refused_with_no_answer_is_a_failed_run() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(agent_spec(Agent::Antigravity, "run the tests, refused"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed, "{outcome:?}");
    let msg = outcome.result["error"].as_str().unwrap();
    assert!(msg.contains("(command)") && msg.contains("Read & edit files refuses commands") && msg.contains("Ask me"), "{msg}");
    assert_eq!(outcome.result["permission_denials"], serde_json::json!(["command"]));
    assert!(events.iter().any(|e| e.kind == "error" && e.payload["message"] == msg), "the page is told why");

    // In a mode that is meant to ask, the message is about the hook.
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Antigravity, "run the tests, refused");
    s.permission_mode = "ask".into();
    s.approval = Some(hook(60, false));
    let dir = repo();
    s.cwd = dir.path().to_path_buf();
    let (outcome, _) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert!(outcome.result["error"].as_str().unwrap().contains("approval hook was set up"), "{outcome:?}");
}

/// A run that did answer keeps its answer; what was refused is listed beside it.
#[tokio::test]
async fn antigravity_refused_but_answered_still_succeeds() {
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, _) = tokio::join!(execute(agent_spec(Agent::Antigravity, "refused, then answered"), tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded, "{outcome:?}");
    assert_eq!(outcome.result["result"], "I could not run the tests, here is the patch.");
    assert_eq!(outcome.result["permission_denials"], serde_json::json!(["command"]));
    // Other agents say nothing like this, so nothing is read into their output.
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, _) = tokio::join!(execute(agent_spec(Agent::Antigravity, "all fine"), tx, stop_rx), drain(rx));
    assert!(outcome.result.get("permission_denials").is_none());
}

/// "Ask me" gives Antigravity a hook for the length of the run, and takes it out again.
#[tokio::test]
async fn antigravity_ask_me_installs_its_hook_for_the_run_only() {
    let dir = repo();
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Antigravity, "show hooks");
    s.permission_mode = "ask".into();
    s.approval = Some(hook(600, false));
    s.cwd = dir.path().to_path_buf();
    let (outcome, _) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded, "{outcome:?}");
    let seen = outcome.result["result"].as_str().unwrap();
    let json: serde_json::Value = serde_json::from_str(seen).unwrap();
    let command = json["sidefleet-approvals"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
    assert_eq!(command, "'/opt/side fleet/sidefleet' policy-hook --agy --socket '/tmp/sf-ask-1/a.sock' --ask --no-policy");
    assert_eq!(json["sidefleet-approvals"]["PreToolUse"][0]["hooks"][0]["timeout"], 660);
    assert!(!dir.path().join(".agents").exists(), "the hook is gone after the run");
    assert_eq!(git(dir.path(), &["status", "--porcelain", "-uall"]), "", "and it never showed in git");
    assert!(!std::fs::read_to_string(dir.path().join(".git/info/exclude")).unwrap().contains("hooks.json"));
}

/// A repo's own hooks stay, and come back exactly as they were.
#[tokio::test]
async fn antigravity_hook_keeps_the_repos_own_hooks() {
    let dir = repo();
    std::fs::create_dir(dir.path().join(".agents")).unwrap();
    let own = "{ \"fmt\": { \"PostToolUse\": [] } }\n";
    std::fs::write(dir.path().join(".agents/hooks.json"), own).unwrap();
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let mut s = agent_spec(Agent::Antigravity, "show hooks");
    s.policy_hook = Some(hook(60, true));
    s.cwd = dir.path().to_path_buf();
    let (outcome, _) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
    let json: serde_json::Value = serde_json::from_str(outcome.result["result"].as_str().unwrap()).unwrap();
    assert!(json["fmt"].is_object() && json["sidefleet-approvals"].is_object(), "{json}");
    let command = json["sidefleet-approvals"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
    assert!(command.ends_with("--agy --socket '/tmp/sf-ask-1/a.sock' --watch"), "{command}");
    assert_eq!(std::fs::read_to_string(dir.path().join(".agents/hooks.json")).unwrap(), own);
}

/// An org that enforces its policies doesn't get a run it can't check.
#[tokio::test]
async fn antigravity_does_not_start_unchecked_when_the_org_enforces() {
    let dir = repo();
    std::fs::create_dir(dir.path().join(".agents")).unwrap();
    std::fs::write(dir.path().join(".agents/hooks.json"), "not json").unwrap();
    for (watch, status) in [(false, RunStatus::Failed), (true, RunStatus::Succeeded)] {
        let (tx, rx) = mpsc::channel(64);
        let (_stop_tx, stop_rx) = watch::channel(false);
        let mut s = agent_spec(Agent::Antigravity, "show hooks");
        s.policy_hook = Some(hook(60, watch));
        s.cwd = dir.path().to_path_buf();
        let (outcome, events) = tokio::join!(execute(s, tx, stop_rx), drain(rx));
        assert_eq!(outcome.status, status, "{outcome:?}");
        assert!(events.iter().any(|e| e.kind == "error"));
        assert_eq!(events.iter().any(|e| e.kind == "started"), watch, "enforcing: the agent never starts");
    }
}
