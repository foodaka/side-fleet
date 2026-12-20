//! Claude Code's one-year sign-in, end to end: a real worker loop against an in-process
//! control plane and a fake `claude` that does what `claude setup-token` does. Needs Postgres.
//!
//! Its own test binary: the worker keeps the token for the whole process, and the other
//! end-to-end tests must not run with it.

use std::time::Duration;

use reqwest::Client;
use serde_json::json;
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};
use sidefleet_worker::worker::{run as run_worker, WorkerConfig};

const TOKEN: &str = "sk-ant-oat01-FakeFakeFakeFakeFakeFake_0123456789";

fn git_init(dir: &std::path::Path) {
    let run = |args: &[&str]| {
        let st = std::process::Command::new("git")
            .arg("-C").arg(dir).args(args)
            .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
            .output().unwrap();
        assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("README.md"), "demo\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "init"]);
}

/// A `claude` whose own login is the file `signed-in`, and which also takes [`TOKEN`] from
/// `CLAUDE_CODE_OAUTH_TOKEN`, as the real one does (before its own login). A task run with the
/// token writes it to `token-seen`.
fn fake_claude(dir: &std::path::Path) -> String {
    let real = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_claude.sh");
    let script = format!(
        r#"#!/bin/sh
M='{marker}'
if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code fake)"; exit 0; fi
if [ "$1 $2" = "auth status" ]; then
  if [ -n "$CLAUDE_CODE_OAUTH_TOKEN" ]; then echo '{{"loggedIn": true, "authMethod": "oauth_token"}}';
  elif [ -f "$M" ]; then echo '{{"loggedIn": true}}'; else echo '{{"loggedIn": false}}'; fi
  exit 0
fi
if [ "$1 $2" = "auth login" ]; then
  echo "If the browser didn't open, visit: https://example.com/oauth/authorize?client=fake&state=login"
  printf 'Paste code here if prompted > '
  read code
  if [ "$code" = "right-code" ]; then touch "$M"; echo "Login successful."; exit 0; fi
  echo "Invalid code."; exit 1
fi
if [ "$1" = "setup-token" ]; then
  [ -n "$CLAUDE_CODE_OAUTH_TOKEN" ] && {{ echo "the sign-in got a token"; exit 1; }}
  echo "Opening browser to sign in..."
  echo "If the browser didn't open, visit: https://example.com/oauth/authorize?client=fake&state=year"
  printf 'Paste code here if prompted > '
  read code
  if [ "$code" = "right-code" ]; then printf '\nYour OAuth token (valid for 1 year):\n\n{token}\n\nStore this token securely.\n'; exit 0; fi
  echo "Invalid code."; exit 1
fi
if [ "$CLAUDE_CODE_OAUTH_TOKEN" = '{token}' ]; then echo "$CLAUDE_CODE_OAUTH_TOKEN" > '{seen}'; exec '{real}' "$@"; fi
if [ -f "$M" ]; then exec '{real}' "$@"; fi
printf '%s\n' '{{"type":"system","subtype":"init","model":"m","session_id":"s","tools":[],"cwd":"/"}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: OAuth session expired and could not be refreshed","session_id":"s"}}'
exit 1
"#,
        marker = dir.join("signed-in").display(),
        seen = dir.join("token-seen").display(),
        token = TOKEN,
        real = real.display(),
    );
    let path = dir.join("claude");
    std::fs::write(&path, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().to_string()
}

async fn dev_json(http: &Client, env: &TestEnv, method: reqwest::Method, path: &str, body: Option<serde_json::Value>) -> serde_json::Value {
    let mut r = http.request(method, format!("{}{path}", env.base_url)).bearer_auth(DEV_KEY);
    if let Some(b) = body {
        r = r.json(&b);
    }
    r.send().await.unwrap().json().await.unwrap_or(serde_json::Value::Null)
}

async fn wait_for(http: &Client, env: &TestEnv, path: &str, what: &str, check: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    for _ in 0..150 {
        let v = dev_json(http, env, reqwest::Method::GET, path, None).await;
        if check(&v) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Signed out, a one-year sign-in from the page saves the token in `worker.env` and the queued
/// task runs with it; removing it takes it out again, and with no login of its own left,
/// Claude Code is signed out on the machine.
#[tokio::test]
async fn a_one_year_sign_in_is_saved_used_and_removed() {
    let env = TestEnv::start().await;
    let http = Client::new();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("demo")).unwrap();
    git_init(&root.join("demo"));
    std::fs::write(root.join("signed-in"), "").unwrap();
    let env_file = root.join("worker.env");
    std::fs::write(&env_file, "SIDEFLEET_PARALLEL=1\n").unwrap();

    let cfg = WorkerConfig {
        control_url: env.base_url.clone(),
        token: WORKER_TOKEN.into(),
        worker_id: "studio".into(),
        display_name: "studio".into(),
        repos_root: root.to_path_buf(),
        claude_bin: fake_claude(root),
        codex_bin: "/nonexistent/codex".into(),
        opencode_bin: "/nonexistent/opencode".into(),
        antigravity_bin: "/nonexistent/agy".into(),
        permission_mode: "acceptEdits".into(),
        max_turns: None,
        extra_args: vec![],
        poll_interval: Duration::from_millis(200),
        heartbeat_interval: Duration::from_millis(500),
        check_sign_in: true,
        scan_depth: 2,
        max_runs: None,
        parallel: 1,
        worktrees_dir: root.join(".worktrees"),
        version: "test".into(),
        allow_remote_update: false,
        approval_exe: None,
        approval_timeout: Duration::from_secs(20),
        env_file: Some(env_file.clone()),
    };
    let worker = tokio::spawn(run_worker(cfg));
    let workers = wait_for(&http, &env, "/v1/workers", "the machine", |v| v.as_array().is_some_and(|a| !a.is_empty())).await;
    assert_eq!(workers[0]["capabilities"]["can_keep_signed_in"], true);
    assert!(workers[0]["capabilities"]["claude_token"].is_null());

    // Its login expires, and a task runs into it.
    std::fs::remove_file(root.join("signed-in")).unwrap();
    let r = dev_json(&http, &env, reqwest::Method::POST, "/v1/runs", Some(json!({"task": "say hi", "model": "claude-haiku-5-5", "repo": "demo"}))).await;
    let run = r["id"].as_str().unwrap().to_string();
    wait_for(&http, &env, "/v1/workers", "the signed-out mark", |v| v[0]["capabilities"]["signed_out"][0]["agent"] == "claude").await;

    // The one-year sign-in, relayed like the regular one.
    let started = dev_json(&http, &env, reqwest::Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": "long_lived"}))).await;
    let sid = started["id"].as_str().unwrap().to_string();
    let s = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the code prompt", |v| v["state"] == "needs_code").await;
    assert_eq!(s["link"], "https://example.com/oauth/authorize?client=fake&state=year");
    dev_json(&http, &env, reqwest::Method::POST, &format!("/v1/sign-ins/{sid}/code"), Some(json!({"code": "right-code"}))).await;
    let done = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the sign-in to finish", |v| v["state"] == "done" || v["state"] == "failed").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["resumed"], 1);
    assert!(!done.to_string().contains(TOKEN), "the token never reaches the control plane");

    let saved = std::fs::read_to_string(&env_file).unwrap();
    assert!(saved.starts_with("SIDEFLEET_PARALLEL=1\n"), "{saved}");
    assert!(saved.contains(&format!("CLAUDE_CODE_OAUTH_TOKEN={TOKEN}\n")));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&env_file).unwrap().permissions().mode() & 0o777, 0o600);

    // The waiting task runs, with the token.
    wait_for(&http, &env, &format!("/v1/runs/{run}"), "the task to run", |r| r["status"] == "succeeded").await;
    assert_eq!(std::fs::read_to_string(root.join("token-seen")).unwrap().trim(), TOKEN);
    let workers = wait_for(&http, &env, "/v1/workers", "the token on the machine card", |v| v[0]["capabilities"]["claude_token"]["removable"] == true).await;
    let caps = &workers[0]["capabilities"];
    assert!(caps["claude_token"]["saved_at"].is_string(), "{caps}");
    assert!(caps["signed_out"].as_array().is_none_or(|a| a.is_empty()), "{caps}");
    assert!(!workers.to_string().contains(TOKEN), "capabilities never carry the token");

    // Removed: no login of its own is left, so Claude Code is signed out here now.
    let started = dev_json(&http, &env, reqwest::Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": "sign_out"}))).await;
    let sid = started["id"].as_str().unwrap().to_string();
    let done = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the removal", |v| v["state"] == "done" || v["state"] == "failed").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["signed_in"], false);
    assert_eq!(std::fs::read_to_string(&env_file).unwrap(), "SIDEFLEET_PARALLEL=1\n");
    let workers = wait_for(&http, &env, "/v1/workers", "the machine to say so", |v| v[0]["capabilities"]["claude_token"].is_null() && v[0]["capabilities"]["signed_out"][0]["agent"] == "claude").await;
    assert!(workers[0]["capabilities"]["signed_out"][0]["message"].as_str().unwrap().contains("one-year sign-in was removed"));

    // A one-year sign-in again, then the regular one: the person picked the regular sign-in,
    // so it replaces the token, which goes from the file.
    for (mode, link) in [("long_lived", "state=year"), ("login", "state=login")] {
        let started = dev_json(&http, &env, reqwest::Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": mode}))).await;
        let sid = started["id"].as_str().unwrap().to_string();
        let s = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the code prompt", |v| v["state"] == "needs_code" || v["state"] == "failed").await;
        assert!(s["link"].as_str().is_some_and(|l| l.ends_with(link)), "{s}");
        dev_json(&http, &env, reqwest::Method::POST, &format!("/v1/sign-ins/{sid}/code"), Some(json!({"code": "right-code"}))).await;
        let done = wait_for(&http, &env, &format!("/v1/sign-ins/{sid}"), "the sign-in to finish", |v| v["state"] == "done" || v["state"] == "failed").await;
        assert_eq!(done["state"], "done", "{mode}: {done}");
    }
    assert_eq!(std::fs::read_to_string(&env_file).unwrap(), "SIDEFLEET_PARALLEL=1\n");
    assert!(root.join("signed-in").exists());
    wait_for(&http, &env, "/v1/workers", "the machine signed in, with no token", |v| {
        v[0]["capabilities"]["claude_token"].is_null() && v[0]["capabilities"]["signed_out"].as_array().is_none_or(|a| a.is_empty())
    })
    .await;

    worker.abort();
    env.teardown().await;
}
