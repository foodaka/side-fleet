//! Executor tests against fake agent scripts (tests/fixtures) that print each
//! agent's output format: Claude Code stream-json, Codex and opencode JSON lines.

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
        guard: None,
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
    s.images = vec![img];
    assert!(s.args().contains(&"--file=/tmp/sidefleet-images/r1/image-1.png".to_string()));
    assert_eq!(s.stdin(), Some("what is wrong here?"));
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
    s.files = vec![f];
    assert!(s.args().contains(&"--file=/tmp/sidefleet-images/r1/files/notes.md".to_string()));
    assert_eq!(s.stdin(), Some("follow these notes"));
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

#[test]
fn every_claude_code_tool_call_goes_through_the_policy_hook() {
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/sidefleet".into(),
        socket: "/tmp/sf-ask-1/a.sock".into(),
        timeout: Duration::from_secs(600),
        watch: false,
        plugin: None,
    };
    for mode in ["acceptEdits", "bypassPermissions", "plan", "ask"] {
        let s = AgentSpec { permission_mode: mode.into(), policy_hook: Some(hook.clone()), ..spec("t") };
        let args = s.args();
        let i = args.iter().position(|a| a == "--settings").unwrap_or_else(|| panic!("--settings in {args:?}"));
        let settings: serde_json::Value = serde_json::from_str(&args[i + 1]).unwrap();
        assert_eq!(settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "'/opt/sidefleet' policy-hook --socket '/tmp/sf-ask-1/a.sock'", "{mode}");
    }
}

/// Codex runs the same hook, from flags (see `crates/worker/src/approval.rs`).
#[test]
fn every_codex_tool_call_goes_through_the_policy_hook() {
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/side fleet/sidefleet".into(),
        socket: "/tmp/sf-ask-1/a.sock".into(),
        timeout: Duration::from_secs(600),
        watch: false,
        plugin: None,
    };
    for (mode, resume) in [("acceptEdits", None), ("bypassPermissions", None), ("plan", Some("thread-1".to_string()))] {
        let s = AgentSpec { permission_mode: mode.into(), policy_hook: Some(hook.clone()), resume_session_id: resume, ..agent_spec(Agent::Codex, "t") };
        let args = s.args();
        let end = args.iter().position(|a| a == "--").unwrap();
        let flags = &args[..end];
        // Codex skips a hook nobody trusted, without a word.
        assert!(flags.contains(&"--dangerously-bypass-hook-trust".to_string()), "{mode}: {args:?}");
        assert!(flags.windows(2).any(|w| w[0] == "-c" && w[1] == "features.hooks=true"), "{mode}");
        // Web search never reaches hooks, so it is off.
        assert!(flags.windows(2).any(|w| w[0] == "-c" && w[1] == "web_search=\"disabled\""), "{mode}");
        let hook_flag = flags.iter().find(|a| a.starts_with("hooks.PreToolUse=")).unwrap_or_else(|| panic!("{mode}: {args:?}"));
        assert_eq!(
            hook_flag,
            r#"hooks.PreToolUse=[{matcher="*",hooks=[{type="command",command="'/opt/side fleet/sidefleet' policy-hook --socket '/tmp/sf-ask-1/a.sock'",timeout=660}]}]"#
        );
    }
    // Without a policy hook, none of it.
    let s = agent_spec(Agent::Codex, "t");
    assert!(!s.args().iter().any(|a| a.contains("hook")));
}

/// opencode gets a plugin, loaded through OPENCODE_CONFIG_CONTENT, on top of any the worker was given.
#[test]
fn opencode_loads_the_policy_plugin() {
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/sidefleet".into(),
        socket: "/tmp/sf-ask-1/a.sock".into(),
        timeout: Duration::from_secs(600),
        watch: false,
        plugin: Some("/tmp/sf-ask-1/sidefleet-policy.mjs".into()),
    };
    let s = AgentSpec { policy_hook: Some(hook), ..agent_spec(Agent::Opencode, "t") };
    let env = s.env();
    let content = &env.iter().find(|(k, _)| *k == "OPENCODE_CONFIG_CONTENT").expect("config content").1;
    let v: serde_json::Value = serde_json::from_str(content).unwrap();
    assert!(v["plugin"].as_array().unwrap().iter().any(|p| p == "file:///tmp/sf-ask-1/sidefleet-policy.mjs"), "{v}");
    let merged: serde_json::Value = serde_json::from_str(&sidefleet_worker::approval::opencode_config(
        std::path::Path::new("/p.mjs"),
        Some(r#"{"plugin":["mine"],"model":"x/y"}"#),
    ))
    .unwrap();
    assert_eq!(merged, serde_json::json!({"plugin": ["mine", "file:///p.mjs"], "model": "x/y"}));
    assert!(!agent_spec(Agent::Opencode, "t").env().iter().any(|(k, _)| *k == "OPENCODE_CONFIG_CONTENT"));
}

fn guarded(agent: Agent, enforcing: bool) -> (AgentSpec, std::sync::Arc<sidefleet_worker::guard::Guard>) {
    let base = agent_spec(agent, "t");
    let mut guard = sidefleet_worker::guard::Guard::new(agent, &base.cwd, enforcing);
    guard.ready_wait = Duration::from_millis(300);
    let guard = std::sync::Arc::new(guard);
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/nonexistent/sidefleet".into(),
        socket: "/nonexistent/a.sock".into(),
        timeout: Duration::from_secs(5),
        watch: !enforcing,
        plugin: (agent == Agent::Opencode).then(|| "/nonexistent/sidefleet-policy.mjs".into()),
    };
    (AgentSpec { policy_hook: Some(hook), guard: Some(guard.clone()), ..base }, guard)
}

fn policy_ask(tool: &str, input: serde_json::Value, id: &str) -> sidefleet_worker::approval::Ask {
    sidefleet_worker::approval::Ask { tool_name: tool.into(), input, tool_use_id: Some(id.into()), kind: Some("policy".into()) }
}

/// The safety net: a tool the policy check never saw stops the task when the org enforces.
#[tokio::test]
async fn a_codex_command_nobody_checked_stops_the_task() {
    let (spec, _guard) = guarded(Agent::Codex, true);
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert_eq!(outcome.result["policy_unchecked"], true, "{}", outcome.result);
    let e = events.iter().find(|e| e.kind == "error").expect("an error on the page");
    assert_eq!(e.payload["unchecked"], "Codex ran `git status --short`");
    assert!(events.iter().any(|e| e.kind == "stopped"), "the agent was stopped");

    // Checked: it goes ahead.
    let (spec, guard) = guarded(Agent::Codex, true);
    guard.saw(&policy_ask("Bash", serde_json::json!({"command": "git status --short"}), "call_1"), &sidefleet_worker::approval::Decision::Defer);
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded, "{events:?}");

    // Watching only: a note, and the task goes on.
    let (spec, _guard) = guarded(Agent::Codex, false);
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded);
    assert!(events.iter().any(|e| e.kind == "warning" && e.payload["message"].as_str().unwrap().contains("git status")), "{events:?}");
}

/// opencode gets its task only once its plugin says it loaded; a call it didn't check stops it.
#[tokio::test]
async fn opencode_needs_its_plugin() {
    // The plugin never loads: the task never reaches opencode.
    let (spec, _guard) = guarded(Agent::Opencode, true);
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert!(outcome.result["error"].as_str().unwrap().contains("didn't load the plugin"), "{}", outcome.result);
    assert!(!events.iter().any(|e| e.kind == "tool_use"), "nothing ran: {events:?}");

    // Loaded, and its call checked: it goes ahead.
    let (spec, guard) = guarded(Agent::Opencode, true);
    guard.mark_ready();
    guard.saw(&policy_ask("bash", serde_json::json!({"command": "git status --short"}), "c1"), &sidefleet_worker::approval::Decision::Defer);
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, _) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded);

    // Loaded, but the call skipped it.
    let (spec, guard) = guarded(Agent::Opencode, true);
    guard.mark_ready();
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, _) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Failed);
    assert_eq!(outcome.result["policy_unchecked"], true);

    // Watching only: the task goes in anyway, with a note.
    let (spec, _guard) = guarded(Agent::Opencode, false);
    let (tx, rx) = mpsc::channel(64);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (outcome, events) = tokio::join!(execute(spec, tx, stop_rx), drain(rx));
    assert_eq!(outcome.status, RunStatus::Succeeded);
    assert!(events.iter().any(|e| e.kind == "warning" && e.payload["message"].as_str().unwrap().contains("didn't load")), "{events:?}");
}

#[test]
fn ask_me_relays_claude_codes_permission_prompts() {
    let hook = sidefleet_worker::agent::ApprovalHook {
        exe: "/opt/sidefleet".into(),
        socket: "/tmp/sf-ask-1/a.sock".into(),
        timeout: Duration::from_secs(600),
        watch: false,
        plugin: None,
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
    // opencode has no prompt relay yet: "Ask me" denies its shell.
    let s = AgentSpec { permission_mode: "ask".into(), ..agent_spec(Agent::Opencode, "t") };
    assert!(s.env().contains(&("OPENCODE_PERMISSION", r#"{"bash":"deny"}"#.to_string())));
}
