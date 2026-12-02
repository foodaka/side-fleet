//! The policy check with the real Codex and opencode CLIs, against a scripted model: no
//! account or network model needed. Ignored by default; run with
//!
//! ```sh
//! cargo build -p sidefleet && cargo test -p sidefleet-worker --test live_agents -- --ignored --test-threads 1
//! ```
//!
//! It needs `codex` (0.158 or newer) and `opencode` (1.x) on PATH, and the `sidefleet` binary
//! (`target/debug/sidefleet`, or `SIDEFLEET_BIN`), which the agents run as their hook. opencode
//! installs its OpenAI-compatible provider package the first time, which needs the network.
//!
//! Each test runs the agent through `agent::execute` with the worker's real hook flags and
//! plugin, and a bridge that denies any command containing DENYME, then checks what ran.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sidefleet_core::{Agent, NewEvent, RunStatus};
use sidefleet_worker::agent::{execute, AgentSpec, ApprovalHook};
use sidefleet_worker::approval::{self, Ask, Bridge, Decision};
use sidefleet_worker::guard::Guard;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

/// One reply of the scripted model: a tool call, or text.
#[derive(Clone)]
enum Step {
    Call(&'static str, Value),
    Say(&'static str),
}

/// A model server that speaks just enough of OpenAI's Responses API (Codex) and chat
/// completions (opencode), answering each request with the next step.
async fn scripted_model(steps: Vec<Step>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let steps = Arc::new(Mutex::new(VecDeque::from(steps)));
    tokio::spawn(async move {
        let mut n = 0;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            n += 1;
            let steps = steps.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 65536];
                let (head_end, length) = loop {
                    let Ok(k) = sock.read(&mut chunk).await else { return };
                    if k == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..k]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                        let length = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                        break (i + 4, length);
                    }
                };
                while buf.len() < head_end + length {
                    let Ok(k) = sock.read(&mut chunk).await else { return };
                    if k == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..k]);
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or_default().to_string();
                if head.starts_with("GET") {
                    let body = json!({"object": "list", "data": [{"id": "mock", "object": "model"}]}).to_string();
                    let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                    let _ = sock.write_all(reply.as_bytes()).await;
                    return;
                }
                let req: Value = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
                // opencode first asks, without tools, for a title: that isn't a step.
                let has_tools = req.get("tools").and_then(Value::as_array).is_some_and(|t| !t.is_empty());
                let step = if has_tools { steps.lock().unwrap().pop_front().unwrap_or(Step::Say("done")) } else { Step::Say("A title") };
                let events = if path.ends_with("/responses") { responses(&step, n) } else { chat(&step, n) };
                let mut reply = String::from("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n");
                for (name, data) in events {
                    if let Some(name) = name {
                        reply.push_str(&format!("event: {name}\n"));
                    }
                    reply.push_str(&format!("data: {data}\n\n"));
                }
                let _ = sock.write_all(reply.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1")
}

fn responses(step: &Step, n: usize) -> Vec<(Option<&'static str>, String)> {
    let item = match step {
        Step::Call(name, args) => json!({"type": "function_call", "id": format!("fc_{n}"), "call_id": format!("call_{n}"), "name": name, "arguments": args.to_string()}),
        Step::Say(text) => json!({"type": "message", "id": format!("msg_{n}"), "role": "assistant", "content": [{"type": "output_text", "text": text, "annotations": []}]}),
    };
    let usage = json!({"input_tokens": 1, "input_tokens_details": null, "output_tokens": 1, "output_tokens_details": null, "total_tokens": 2});
    vec![
        (Some("response.created"), json!({"type": "response.created", "response": {"id": format!("resp_{n}")}}).to_string()),
        (Some("response.output_item.done"), json!({"type": "response.output_item.done", "output_index": 0, "item": item}).to_string()),
        (Some("response.completed"), json!({"type": "response.completed", "response": {"id": format!("resp_{n}"), "usage": usage}}).to_string()),
    ]
}

fn chat(step: &Step, n: usize) -> Vec<(Option<&'static str>, String)> {
    let base = json!({"id": format!("chatcmpl_{n}"), "object": "chat.completion.chunk", "created": 0, "model": "mock"});
    let with = |choices: Value, usage: bool| {
        let mut v = base.clone();
        v["choices"] = choices;
        if usage {
            v["usage"] = json!({"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2});
        }
        (None, v.to_string())
    };
    let (delta, finish) = match step {
        Step::Call(name, args) => (
            json!({"role": "assistant", "tool_calls": [{"index": 0, "id": format!("call_{n}"), "type": "function", "function": {"name": name, "arguments": args.to_string()}}]}),
            "tool_calls",
        ),
        Step::Say(text) => (json!({"role": "assistant", "content": text}), "stop"),
    };
    vec![
        with(json!([{"index": 0, "delta": delta, "finish_reason": null}]), false),
        with(json!([{"index": 0, "delta": {}, "finish_reason": finish}]), true),
        (None, "[DONE]".to_string()),
    ]
}

fn sidefleet_bin() -> PathBuf {
    std::env::var_os("SIDEFLEET_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/sidefleet"))
}

fn on_path(bin: &str) -> bool {
    std::process::Command::new(bin).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// A script that runs `bin` with `env` set, as the agent's executable.
fn wrapper(dir: &Path, bin: &str, env: &[(&str, String)]) -> String {
    let path = dir.join(format!("{bin}-wrapper.sh"));
    let sets: String = env.iter().map(|(k, v)| format!("export {k}='{v}'\n")).collect();
    std::fs::write(&path, format!("#!/bin/sh\n{sets}exec {bin} \"$@\"\n")).unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path.to_string_lossy().to_string()
}

/// A bridge that denies commands with DENYME in them, and tells the guard what it saw.
fn bridge(guard: Arc<Guard>) -> (Bridge, Arc<Mutex<Vec<Ask>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let dir = approval::socket_dir(uuid::Uuid::new_v4());
    let b = Bridge::start(dir, move |ask: Ask| {
        let (guard, seen) = (guard.clone(), seen.clone());
        async move {
            if ask.kind.as_deref() == Some(approval::READY_KIND) {
                guard.mark_ready();
                return Decision::Defer;
            }
            seen.lock().unwrap().push(ask.clone());
            let d = if ask.input.to_string().contains("DENYME") { Decision::Deny("Denied by the test policy.".into()) } else { Decision::Defer };
            guard.saw(&ask, &d);
            d
        }
    })
    .unwrap();
    (b, asked)
}

async fn run(spec: AgentSpec) -> (sidefleet_worker::agent::Outcome, Vec<NewEvent>) {
    let (tx, mut rx) = mpsc::channel(256);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let drain = async move {
        let mut out = Vec::new();
        while let Some(e) = rx.recv().await {
            out.push(e);
        }
        out
    };
    tokio::time::timeout(Duration::from_secs(120), async { tokio::join!(execute(spec, tx, stop_rx), drain) }).await.expect("the agent finished")
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::process::Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap();
    dir
}

fn spec(agent: Agent, bin: String, cwd: &Path, model: &str, hook: ApprovalHook, guard: Arc<Guard>) -> AgentSpec {
    AgentSpec {
        agent,
        bin,
        task: "do the thing".into(),
        model: model.into(),
        effort: None,
        cwd: cwd.to_path_buf(),
        // No sandbox: Codex's bubblewrap sandbox can't start on every Linux box, and the hook
        // must hold without it.
        permission_mode: "bypassPermissions".into(),
        max_turns: None,
        extra_args: vec![],
        resume_session_id: None,
        images: vec![],
        files: vec![],
        approval: None,
        policy_hook: Some(hook),
        guard: Some(guard),
    }
}

fn codex_home(dir: &Path, model_url: &str) -> PathBuf {
    let home = dir.join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        format!(
            "model_provider = \"mock\"\nmodel = \"mock\"\n\n[model_providers.mock]\nname = \"mock\"\nbase_url = \"{model_url}\"\nwire_api = \"responses\"\nenv_key = \"SF_MOCK_KEY\"\nstream_max_retries = 0\nrequest_max_retries = 0\n"
        ),
    )
    .unwrap();
    home
}

#[tokio::test]
#[ignore = "runs the real Codex CLI; see the top of the file"]
async fn codex_runs_every_tool_call_past_the_check() {
    if !on_path("codex") || !sidefleet_bin().exists() {
        eprintln!("skipped: needs codex on PATH and {}", sidefleet_bin().display());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let wt = repo();
    let w = wt.path().to_string_lossy().to_string();
    let model = scripted_model(vec![
        Step::Call("exec_command", json!({"cmd": format!("echo allowed > {w}/ok.txt")})),
        Step::Call("exec_command", json!({"cmd": format!("echo DENYME > {w}/bad.txt")})),
        Step::Call("exec_command", json!({"cmd": "apply_patch <<'PATCH'\n*** Begin Patch\n*** Add File: hello.txt\n+hi\n*** End Patch\nPATCH"})),
        Step::Say("done"),
    ])
    .await;
    let home = codex_home(tmp.path(), &model);
    let bin = wrapper(tmp.path(), "codex", &[("CODEX_HOME", home.to_string_lossy().to_string()), ("SF_MOCK_KEY", "x".into())]);
    let guard = Arc::new(Guard::new(Agent::Codex, wt.path(), true));
    let (b, asked) = bridge(guard.clone());
    let hook = ApprovalHook { exe: sidefleet_bin(), socket: b.socket.clone(), timeout: Duration::from_secs(30), watch: false, plugin: None };
    let (outcome, events) = run(spec(Agent::Codex, bin, wt.path(), "", hook, guard)).await;

    assert_eq!(outcome.status, RunStatus::Succeeded, "{}\n{events:#?}", outcome.result);
    assert!(wt.path().join("ok.txt").exists(), "the allowed command ran");
    assert!(!wt.path().join("bad.txt").exists(), "the denied command didn't");
    assert!(wt.path().join("hello.txt").exists(), "the patch was applied");
    let tools: Vec<String> = asked.lock().unwrap().iter().map(|a| a.tool_name.clone()).collect();
    assert_eq!(tools, ["Bash", "Bash", "Bash"], "every call was checked");
    assert!(!events.iter().any(|e| e.payload.get("unchecked").is_some()), "{events:#?}");
}

/// A hook that can't run lets Codex go ahead (Codex treats a failed hook as no answer), so the
/// guard has to catch what ran and stop the task.
#[tokio::test]
#[ignore = "runs the real Codex CLI; see the top of the file"]
async fn codex_with_a_broken_hook_is_stopped() {
    if !on_path("codex") {
        eprintln!("skipped: needs codex on PATH");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let wt = repo();
    let w = wt.path().to_string_lossy().to_string();
    let model = scripted_model(vec![
        Step::Call("exec_command", json!({"cmd": format!("echo first > {w}/first.txt")})),
        Step::Call("exec_command", json!({"cmd": format!("echo second > {w}/second.txt")})),
        Step::Say("done"),
    ])
    .await;
    let home = codex_home(tmp.path(), &model);
    let bin = wrapper(tmp.path(), "codex", &[("CODEX_HOME", home.to_string_lossy().to_string()), ("SF_MOCK_KEY", "x".into())]);
    let guard = Arc::new(Guard::new(Agent::Codex, wt.path(), true));
    let (b, asked) = bridge(guard.clone());
    let hook = ApprovalHook { exe: "/nonexistent/sidefleet".into(), socket: b.socket.clone(), timeout: Duration::from_secs(30), watch: false, plugin: None };
    let (outcome, events) = run(spec(Agent::Codex, bin, wt.path(), "", hook, guard)).await;

    assert_eq!(outcome.status, RunStatus::Failed, "{events:#?}");
    assert_eq!(outcome.result["policy_unchecked"], true);
    assert!(asked.lock().unwrap().is_empty());
    let e = events.iter().find(|e| e.payload.get("unchecked").is_some()).expect("the page says what ran");
    assert!(e.payload["unchecked"].as_str().unwrap().contains("first.txt"), "{e:?}");
    assert!(!wt.path().join("second.txt").exists(), "nothing ran after it");
}

fn opencode_config(dir: &Path, model_url: &str) -> PathBuf {
    let conf = dir.join("opencode-config");
    std::fs::create_dir_all(&conf).unwrap();
    std::fs::write(
        conf.join("opencode.json"),
        json!({"provider": {"mock": {"npm": "@ai-sdk/openai-compatible", "name": "Mock", "options": {"baseURL": model_url, "apiKey": "x"},
                                     "models": {"mock": {"name": "Mock", "tool_call": true}}}}})
        .to_string(),
    )
    .unwrap();
    conf
}

#[tokio::test]
#[ignore = "runs the real opencode CLI; see the top of the file"]
async fn opencode_runs_every_tool_call_past_the_check() {
    if !on_path("opencode") || !sidefleet_bin().exists() {
        eprintln!("skipped: needs opencode on PATH and {}", sidefleet_bin().display());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let wt = repo();
    let w = wt.path().to_string_lossy().to_string();
    let model = scripted_model(vec![
        Step::Call("bash", json!({"command": "echo allowed > ok.txt", "description": "ok"})),
        Step::Call("bash", json!({"command": "echo DENYME > bad.txt", "description": "bad"})),
        Step::Call("write", json!({"filePath": format!("{w}/w.txt"), "content": "hi"})),
        Step::Say("done"),
    ])
    .await;
    let conf = opencode_config(tmp.path(), &model);
    let bin = wrapper(tmp.path(), "opencode", &[("OPENCODE_CONFIG_DIR", conf.to_string_lossy().to_string())]);
    let guard = Arc::new(Guard::new(Agent::Opencode, wt.path(), true));
    let (b, asked) = bridge(guard.clone());
    let plugin = b.socket.with_file_name("sidefleet-policy.mjs");
    std::fs::write(&plugin, approval::opencode_plugin(&sidefleet_bin(), &b.socket, false)).unwrap();
    let hook = ApprovalHook { exe: sidefleet_bin(), socket: b.socket.clone(), timeout: Duration::from_secs(30), watch: false, plugin: Some(plugin) };
    let (outcome, events) = run(spec(Agent::Opencode, bin, wt.path(), "mock/mock", hook, guard)).await;

    assert_eq!(outcome.status, RunStatus::Succeeded, "{}\n{events:#?}", outcome.result);
    assert!(wt.path().join("ok.txt").exists(), "the allowed command ran");
    assert!(!wt.path().join("bad.txt").exists(), "the denied command didn't");
    assert!(wt.path().join("w.txt").exists(), "the write went ahead");
    let tools: Vec<String> = asked.lock().unwrap().iter().map(|a| a.tool_name.clone()).collect();
    assert_eq!(tools, ["bash", "bash", "write"], "every call was checked");
    assert!(!events.iter().any(|e| e.payload.get("unchecked").is_some()), "{events:#?}");
}

/// A plugin that never says it loaded: the task never reaches opencode.
#[tokio::test]
#[ignore = "runs the real opencode CLI; see the top of the file"]
async fn opencode_without_its_plugin_gets_no_task() {
    if !on_path("opencode") {
        eprintln!("skipped: needs opencode on PATH");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let wt = repo();
    let model = scripted_model(vec![Step::Call("bash", json!({"command": "echo ran > ran.txt", "description": "x"})), Step::Say("done")]).await;
    let conf = opencode_config(tmp.path(), &model);
    let bin = wrapper(tmp.path(), "opencode", &[("OPENCODE_CONFIG_DIR", conf.to_string_lossy().to_string())]);
    let mut g = Guard::new(Agent::Opencode, wt.path(), true);
    g.ready_wait = Duration::from_secs(20);
    let guard = Arc::new(g);
    let (b, _asked) = bridge(guard.clone());
    let plugin = b.socket.with_file_name("sidefleet-policy.mjs");
    std::fs::write(&plugin, approval::opencode_plugin(Path::new("/nonexistent/sidefleet"), &b.socket, false)).unwrap();
    let hook = ApprovalHook { exe: "/nonexistent/sidefleet".into(), socket: b.socket.clone(), timeout: Duration::from_secs(30), watch: false, plugin: Some(plugin) };
    let (outcome, events) = run(spec(Agent::Opencode, bin, wt.path(), "mock/mock", hook, guard)).await;

    assert_eq!(outcome.status, RunStatus::Failed, "{events:#?}");
    assert!(outcome.result["error"].as_str().unwrap().contains("didn't load the plugin"));
    assert!(!wt.path().join("ran.txt").exists());
}
