//! The "waiting on you" inbox end to end: tasks enter it when a tool call needs
//! approval, or they finish, fail, hit a usage limit or lose their machine, and
//! leave it when answered, opened, replied to or dismissed, per viewer; the SSE
//! stream follows along and opted-in browsers get a web push. Needs Postgres
//! (docker compose up -d).

use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use futures::StreamExt;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::push::{generate_private_key, Vapid, DEFAULT_SUBJECT};
use sidefleet_server::test_support::{TestEnv, DEV_KEY, WORKER_TOKEN};
use tokio::sync::mpsc;

struct Api {
    c: Client,
    base: String,
    /// Session cookie of a signed-in user; the developer key otherwise.
    cookie: Option<String>,
    /// Org to act in (signed-in users).
    org: Option<String>,
}

impl Api {
    fn dev(env: &TestEnv) -> Api {
        Api { c: Client::new(), base: env.base_url.clone(), cookie: None, org: None }
    }
    async fn user(env: &TestEnv, login: &str) -> Api {
        Api { c: Client::new(), base: env.base_url.clone(), cookie: Some(env.github_login(login).await), org: None }
    }
    fn req(&self, m: Method, path: &str) -> reqwest::RequestBuilder {
        let r = self.c.request(m, format!("{}{}", self.base, path));
        let r = match &self.org {
            Some(o) => r.header("x-sidefleet-org", o),
            None => r,
        };
        match &self.cookie {
            Some(c) => r.header("cookie", format!("sf_session={c}")),
            None => r.bearer_auth(DEV_KEY),
        }
    }
    async fn call(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.req(m, path);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn create_run(&self, task: &str, extra: Value) -> String {
        let mut body = json!({"task": task, "model": "claude-sonnet-5-5", "repo": "proj"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let (s, v) = self.call(Method::POST, "/v1/runs", Some(body)).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        v["id"].as_str().unwrap().to_string()
    }
    async fn reply(&self, id: &str) -> String {
        let (s, v) = self.call(Method::POST, &format!("/v1/runs/{id}/messages"), Some(json!({"task": "and now this"}))).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        v["id"].as_str().unwrap().to_string()
    }
    /// (task id, reason) of each inbox item, newest first.
    async fn inbox(&self) -> Vec<(String, String)> {
        let (s, v) = self.call(Method::GET, "/v1/inbox", None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["items"].as_array().unwrap().iter().map(|i| (i["id"].as_str().unwrap().to_string(), i["reason"].as_str().unwrap().to_string())).collect()
    }
    /// Approve or deny (`verb`) a tool call of `run`.
    async fn decide(&self, run: &str, approval: &str, verb: &str) {
        let (s, v) = self.call(Method::POST, &format!("/v1/runs/{run}/approvals/{approval}/{verb}"), None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    async fn dismiss(&self, id: &str) {
        let (s, v) = self.call(Method::POST, &format!("/v1/inbox/{id}/dismiss"), None).await;
        assert_eq!(s, StatusCode::NO_CONTENT, "{v}");
    }
}

/// A worker on the static token, in the default org; `token` for an org's own.
struct Machine {
    c: Client,
    base: String,
    token: String,
    id: String,
}

impl Machine {
    async fn start(env: &TestEnv, token: &str, id: &str) -> Machine {
        let m = Machine { c: Client::new(), base: env.base_url.clone(), token: token.into(), id: id.into() };
        m.register(&[]).await;
        m
    }
    async fn call(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let r = self.c.post(format!("{}{}", self.base, path)).bearer_auth(&self.token).json(&body).send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    /// Register (again), saying which runs are still going; any other run it held is lost.
    async fn register(&self, active: &[&str]) {
        let caps = json!({"repos": [{"name": "proj", "path": "/tmp/proj", "id": ""}], "agents": {"claude": {"version": "1", "signed_in": true}}});
        let (s, v) = self.call("/v1/worker/register", json!({"id": self.id, "display_name": self.id, "capabilities": caps, "active_runs": active})).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    async fn claim(&self) -> String {
        let (s, v) = self.call("/v1/worker/claim", json!({"worker_id": self.id, "repos": ["proj"], "busy_repos": [], "agents": ["claude"]})).await;
        assert_eq!(s, StatusCode::OK, "nothing to claim: {v}");
        v["id"].as_str().unwrap().to_string()
    }
    /// Ask whether a tool call of `run` may go ahead; returns the approval's id.
    async fn ask(&self, run: &str, tool: &str, input: Value, timeout_secs: Option<u64>) -> String {
        let body = json!({"tool_name": tool, "input": input, "timeout_secs": timeout_secs});
        let (s, v) = self.call(&format!("/v1/worker/runs/{run}/approvals?worker_id={}", self.id), body).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        v["id"].as_str().unwrap().to_string()
    }
    async fn finish(&self, run: &str, status: &str, extra: Value) {
        // Report a session, as an agent does, so the thread can be replied to.
        let (s, _) = self
            .call(&format!("/v1/worker/runs/{run}/events?worker_id={}", self.id), json!({"events": [{"kind": "agent_init", "payload": {"session_id": format!("s-{run}")}}]}))
            .await;
        assert_eq!(s, StatusCode::OK);
        let mut body = json!({"status": status, "result": {"text": "done"}});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let (s, v) = self.call(&format!("/v1/worker/runs/{run}/finish?worker_id={}", self.id), body).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
}

fn ids(items: &[(String, String)]) -> Vec<&str> {
    items.iter().map(|(i, _)| i.as_str()).collect()
}

#[tokio::test]
async fn tasks_enter_the_inbox_when_they_need_you_and_leave_when_handled() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    assert!(api.inbox().await.is_empty());

    // Queued and running: nothing to do yet.
    let a = api.create_run("Task A", json!({})).await;
    assert!(api.inbox().await.is_empty());
    assert_eq!(m.claim().await, a);
    assert!(api.inbox().await.is_empty());

    // Finished: waits for a reply.
    m.finish(&a, "succeeded", json!({})).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "finished".into())]);
    let (_, v) = api.call(Method::GET, "/v1/inbox", None).await;
    let item = &v["items"][0];
    assert_eq!(item["title"], "Task A");
    assert_eq!(item["label"], "Finished, waiting for your reply");
    assert!(item["since"].is_string() && item["run_id"] == a.as_str());

    // Opening it (the page dismisses what it opens) takes it out, and it stays out across reloads.
    api.dismiss(&a).await;
    assert!(api.inbox().await.is_empty());
    assert!(api.inbox().await.is_empty());

    // A reply is work again; when that finishes the task is back.
    let r = api.reply(&a).await;
    assert!(api.inbox().await.is_empty());
    assert_eq!(m.claim().await, r);
    m.finish(&r, "succeeded", json!({})).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "finished".into())]);
    // Dismissing by a follow-up's id dismisses its task.
    api.dismiss(&r).await;
    assert!(api.inbox().await.is_empty());

    // Failed.
    let b = api.create_run("Task B", json!({})).await;
    m.claim().await;
    m.finish(&b, "failed", json!({})).await;
    // A usage limit with nowhere else to go.
    let c = api.create_run("Task C", json!({})).await;
    m.claim().await;
    m.finish(&c, "failed", json!({"usage_limit": {}})).await;
    // Stopped by you: not news.
    let d = api.create_run("Task D", json!({})).await;
    api.call(Method::POST, &format!("/v1/runs/{d}/stop"), None).await;
    let items = api.inbox().await;
    assert_eq!(items, vec![(c.clone(), "usage_limit".into()), (b.clone(), "failed".into())], "newest first");

    // Archived tasks drop out.
    api.call(Method::POST, &format!("/v1/runs/{b}/archive"), Some(json!({"archived": true}))).await;
    assert_eq!(ids(&api.inbox().await), [c.as_str()]);

    // Clear all.
    let (s, _) = api.call(Method::POST, "/v1/inbox/dismiss-all", None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(api.inbox().await.is_empty());

    // Unknown tasks cannot be dismissed.
    let (s, _) = api.call(Method::POST, &format!("/v1/inbox/{}/dismiss", uuid::Uuid::new_v4()), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_dropped_machine_puts_the_task_in_the_inbox() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "laptop").await;

    // Without failover the run fails when the machine comes back without it.
    let a = api.create_run("Stuck", json!({})).await;
    m.claim().await;
    m.register(&[]).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "machine_lost".into())]);
    api.dismiss(&a).await;

    // With failover it moves: waiting for another machine is in the inbox, being picked up is not.
    let b = api.create_run("Moves", json!({"failover": true})).await;
    m.claim().await;
    m.register(&[]).await;
    let (_, v) = api.call(Method::GET, "/v1/inbox", None).await;
    assert_eq!(v["items"][0]["id"], b.as_str());
    assert_eq!(v["items"][0]["reason"], "machine_lost");
    assert_eq!(v["items"][0]["detail"], "moved; waiting for another machine");
    let other = Machine::start(&env, WORKER_TOKEN, "desktop").await;
    other.claim().await;
    assert!(api.inbox().await.is_empty());
}

#[tokio::test]
async fn each_person_has_their_own_inbox() {
    let env = TestEnv::start_hosted().await;
    let alice = Api::user(&env, "alice").await;
    let mut carol = Api::user(&env, "carol").await;
    let (_, me) = alice.call(Method::GET, "/v1/me", None).await;
    let org = me["orgs"][0]["id"].as_str().unwrap().to_string();
    let (s, _) = alice.call(Method::POST, &format!("/v1/orgs/{org}/members"), Some(json!({"login": "carol"}))).await;
    assert_eq!(s, StatusCode::OK);
    carol.org = Some(org.clone());
    // Both have looked at the inbox before the task finishes.
    assert!(alice.inbox().await.is_empty());
    assert!(carol.inbox().await.is_empty());

    let (_, tok) = alice.call(Method::POST, &format!("/v1/orgs/{org}/tokens"), Some(json!({"name": "m"}))).await;
    let m = Machine::start(&env, tok["token"].as_str().unwrap(), "m1").await;
    let a = alice.create_run("Shared task", json!({})).await;
    m.claim().await;
    m.finish(&a, "succeeded", json!({})).await;
    // A task waits on whoever started it, not on the whole team.
    assert_eq!(ids(&alice.inbox().await), [a.as_str()]);
    assert!(carol.inbox().await.is_empty());

    alice.dismiss(&a).await;
    assert!(alice.inbox().await.is_empty());

    // The developer key's inbox is the default org's: none of this.
    assert!(Api::dev(&env).inbox().await.is_empty());
}

#[tokio::test]
async fn a_tool_call_waiting_for_approval_puts_its_task_first_until_answered() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    let m2 = Machine::start(&env, WORKER_TOKEN, "box2").await;

    let done = api.create_run("Done earlier", json!({})).await;
    m.claim().await;
    m.finish(&done, "succeeded", json!({})).await;

    let a = api.create_run("Asks first", json!({"permission_mode": "ask"})).await;
    assert_eq!(m.claim().await, a);
    assert_eq!(api.inbox().await, vec![(done.clone(), "finished".into())], "running is not news");

    // Asking puts it in the inbox, with what it wants to do.
    let first = m.ask(&a, "Bash", json!({"command": "rm -rf build"}), None).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "approval_needed".into()), (done.clone(), "finished".into())]);
    let (_, v) = api.call(Method::GET, "/v1/inbox", None).await;
    assert_eq!(v["items"][0]["label"], "Needs your approval");
    assert_eq!(v["items"][0]["detail"], "Bash: rm -rf build");
    assert_eq!(v["items"][0]["run_id"], a.as_str());

    // Opening it doesn't take it out while the command waits: 1 finished + 1 held = 2.
    api.call(Method::POST, &format!("/v1/inbox/{a}/dismiss"), None).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "approval_needed".into()), (done.clone(), "finished".into())]);

    // It outranks a task that finished after it asked.
    let later = api.create_run("Finished later", json!({})).await;
    m2.claim().await;
    m2.finish(&later, "succeeded", json!({})).await;
    assert_eq!(ids(&api.inbox().await), [a.as_str(), later.as_str(), done.as_str()]);

    // A second question while the first waits: still one entry, for the first.
    let second = m.ask(&a, "WebFetch", json!({"url": "https://example.com"}), None).await;
    let (_, v) = api.call(Method::GET, "/v1/inbox", None).await;
    assert_eq!(v["items"][0]["detail"], "Bash: rm -rf build");
    api.decide(&a, &first, "approve").await;
    let (_, v) = api.call(Method::GET, "/v1/inbox", None).await;
    assert_eq!((v["items"][0]["id"].as_str(), v["items"][0]["detail"].as_str()), (Some(a.as_str()), Some("WebFetch: https://example.com")));

    // Answered: the agent is back at work and the task leaves the inbox.
    api.decide(&a, &second, "deny").await;
    assert_eq!(ids(&api.inbox().await), [later.as_str(), done.as_str()]);

    // Asked again and approved: in, then out.
    let third = m.ask(&a, "Edit", json!({"file_path": "src/main.rs"}), None).await;
    assert_eq!(api.inbox().await[0], (a.clone(), "approval_needed".into()));
    api.decide(&a, &third, "approve").await;
    assert_eq!(ids(&api.inbox().await), [later.as_str(), done.as_str()]);

    // Past its deadline it no longer waits on you, even before the worker reads it and it turns
    // expired: the task says the call ran out instead, until you look.
    m.ask(&a, "Bash", json!({"command": "make"}), Some(1)).await;
    assert_eq!(api.inbox().await[0].1, "approval_needed");
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "approval_expired".into()), (later.clone(), "finished".into()), (done.clone(), "finished".into())]);
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM approvals WHERE status = 'pending'").fetch_one(&env.pool).await.unwrap();
    assert_eq!(pending, 1, "still pending in the table");

    // The run ending cancels what it asked: the task is then simply finished.
    m.ask(&a, "Bash", json!({"command": "make test"}), None).await;
    assert_eq!(api.inbox().await[0].1, "approval_needed");
    m.finish(&a, "succeeded", json!({})).await;
    assert_eq!(api.inbox().await, vec![(a.clone(), "finished".into()), (later.clone(), "finished".into()), (done.clone(), "finished".into())]);

    // A follow-up's question belongs to its task.
    let r = api.reply(&a).await;
    assert_eq!(m.claim().await, r);
    let q = m.ask(&r, "Bash", json!({"command": "ls"}), None).await;
    assert_eq!(api.inbox().await[0], (a.clone(), "approval_needed".into()));
    api.decide(&r, &q, "approve").await;
    assert_eq!(ids(&api.inbox().await), [later.as_str(), done.as_str()]);
}

/// Next `inbox` event's items from an SSE response, within `timeout`.
async fn next_inbox(stream: &mut (impl futures::Stream<Item = reqwest::Result<bytes::Bytes>> + Unpin), buf: &mut String, timeout: Duration) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        while let Some(i) = buf.find("\n\n") {
            let frame = buf[..i].to_string();
            *buf = buf[i + 2..].to_string();
            if frame.lines().any(|l| l == "event: inbox") {
                let data: String = frame.lines().filter_map(|l| l.strip_prefix("data: ")).collect();
                return Some(serde_json::from_str::<Value>(&data).unwrap()["items"].clone());
            }
        }
        let chunk = tokio::time::timeout_at(deadline, stream.next()).await.ok()??.ok()?;
        buf.push_str(&String::from_utf8_lossy(&chunk));
    }
}

#[tokio::test]
async fn the_inbox_stream_follows_changes() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    let r = api.req(Method::GET, "/v1/inbox/events").send().await.unwrap();
    assert!(r.headers()["content-type"].to_str().unwrap().starts_with("text/event-stream"));
    let mut stream = Box::pin(r.bytes_stream());
    let mut buf = String::new();
    let t = Duration::from_secs(5);
    assert_eq!(next_inbox(&mut stream, &mut buf, t).await.unwrap(), json!([]), "the list right away");

    let a = api.create_run("Streamed", json!({})).await;
    m.claim().await;
    m.finish(&a, "succeeded", json!({})).await;
    let items = next_inbox(&mut stream, &mut buf, t).await.expect("an update when the task finishes");
    assert_eq!(items[0]["id"], a.as_str());
    assert_eq!(items[0]["reason"], "finished");

    api.dismiss(&a).await;
    assert_eq!(next_inbox(&mut stream, &mut buf, t).await.unwrap(), json!([]), "an update when it is dismissed");
}

/// A stand-in push service: records each request's Authorization header and body;
/// `/gone/...` answers 410 like an expired subscription.
async fn fake_push_service() -> (String, mpsc::UnboundedReceiver<(String, String, Vec<u8>)>) {
    use axum::{body::Bytes, extract::OriginalUri, http::HeaderMap, routing::post, Router};
    let (tx, rx) = mpsc::unbounded_channel();
    let app = Router::new().route(
        "/{*path}",
        post(move |uri: OriginalUri, headers: HeaderMap, body: Bytes| {
            let tx = tx.clone();
            async move {
                let auth = headers.get("authorization").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
                assert_eq!(headers["content-encoding"], "aes128gcm");
                let _ = tx.send((uri.path().to_string(), auth, body.to_vec()));
                if uri.path().starts_with("/gone/") { StatusCode::GONE } else { StatusCode::CREATED }
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), rx)
}

/// A browser's push subscription: its secret key, auth secret, and what it sends the server.
fn browser(endpoint: &str) -> (p256::SecretKey, [u8; 16], Value) {
    let secret = p256::SecretKey::random(&mut rand::rngs::OsRng);
    let auth: [u8; 16] = rand::random();
    let sub = json!({"endpoint": endpoint, "keys": {
        "p256dh": URL_SAFE_NO_PAD.encode(secret.public_key().to_encoded_point(false).as_bytes()),
        "auth": URL_SAFE_NO_PAD.encode(auth),
    }});
    (secret, auth, sub)
}

#[tokio::test]
async fn opted_in_browsers_get_a_push_with_only_title_and_reason() {
    let key = generate_private_key();
    let env = TestEnv::start_with(|c| c.vapid = Some(Vapid::from_private_key(&key, DEFAULT_SUBJECT).unwrap())).await;
    env.state.inbox.allow_any_push_host(true);
    env.state.inbox.set_push_delay(Duration::from_millis(300));
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    let (push_base, mut pushes) = fake_push_service().await;

    let (_, v) = api.call(Method::GET, "/v1/push", None).await;
    assert_eq!(v["available"], true);
    let public_key = v["public_key"].as_str().unwrap().to_string();

    // Nobody subscribed: a finished task sends nothing.
    let quiet = api.create_run("Quiet", json!({})).await;
    m.claim().await;
    m.finish(&quiet, "succeeded", json!({})).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(pushes.try_recv().is_err());

    // Only real browser push services are accepted (unless the test allows any host).
    env.state.inbox.allow_any_push_host(false);
    let (s, _) = api.call(Method::POST, "/v1/push/subscriptions", Some(browser("http://127.0.0.1:1/x").2)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    env.state.inbox.allow_any_push_host(true);

    let (secret, auth, sub) = browser(&format!("{push_base}/push/browser-1"));
    let (s, v) = api.call(Method::POST, "/v1/push/subscriptions", Some(sub)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (_, _, gone) = browser(&format!("{push_base}/gone/browser-2"));
    api.call(Method::POST, "/v1/push/subscriptions", Some(gone)).await;

    let secret_task = "Rotate the API key sk-live-123\nand redeploy";
    let a = api.create_run(secret_task, json!({})).await;
    let run = m.claim().await;
    let (s, _) = m
        .call(&format!("/v1/worker/runs/{run}/events?worker_id=box"), json!({"events": [{"kind": "assistant_text", "payload": {"text": "the password is hunter2"}}]}))
        .await;
    assert_eq!(s, StatusCode::OK);
    m.finish(&a, "failed", json!({})).await;

    let mut got = Vec::new();
    for _ in 0..2 {
        got.push(tokio::time::timeout(Duration::from_secs(5), pushes.recv()).await.expect("a push").unwrap());
    }
    got.sort_by(|a, b| b.0.cmp(&a.0)); // /push/… before /gone/…
    let (path, authz, body) = got.remove(0);
    assert_eq!(path, "/push/browser-1");
    assert!(authz.starts_with("vapid t=") && authz.ends_with(&format!(", k={public_key}")), "{authz}");
    let plain = web_push_native::decrypt(body, &secret, web_push_native::Auth::from_slice(&auth)).expect("decrypts with the browser's keys");
    let msg: Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(msg["title"], "Rotate the API key sk-live-123…");
    assert_eq!(msg["reason"], "failed");
    assert_eq!(msg["url"], format!("/#/runs/{a}"));
    let text = String::from_utf8_lossy(&plain);
    assert!(!text.contains("hunter2") && !text.contains("redeploy"), "no agent output, only the title's first line: {text}");

    // The push service said the second browser is gone: it is forgotten.
    let mut n = 0;
    for _ in 0..50 {
        n = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM push_subscriptions").fetch_one(&env.pool).await.unwrap();
        if n == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(n, 1);

    // Opened before the push went out: no push.
    env.state.inbox.set_push_delay(Duration::from_millis(1500));
    let b = api.create_run("Seen quickly", json!({})).await;
    m.claim().await;
    m.finish(&b, "succeeded", json!({})).await;
    api.dismiss(&b).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(pushes.try_recv().is_err(), "a task opened right away is not pushed");

    // Turning it off stops pushes.
    let (s, _) = api.call(Method::DELETE, "/v1/push/subscriptions", Some(json!({"endpoint": format!("{push_base}/push/browser-1")}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM push_subscriptions").fetch_one(&env.pool).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn each_approval_wait_is_pushed_once() {
    let key = generate_private_key();
    let env = TestEnv::start_with(|c| c.vapid = Some(Vapid::from_private_key(&key, DEFAULT_SUBJECT).unwrap())).await;
    env.state.inbox.allow_any_push_host(true);
    env.state.inbox.set_push_delay(Duration::from_millis(300));
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    let (push_base, mut pushes) = fake_push_service().await;
    let (secret, auth, sub) = browser(&format!("{push_base}/push/phone"));
    let (s, _) = api.call(Method::POST, "/v1/push/subscriptions", Some(sub)).await;
    assert_eq!(s, StatusCode::CREATED);
    let next_push = |pushes: &mut mpsc::UnboundedReceiver<(String, String, Vec<u8>)>| {
        let body = pushes.try_recv().expect("a push").2;
        let plain = web_push_native::decrypt(body, &secret, web_push_native::Auth::from_slice(&auth)).unwrap();
        serde_json::from_slice::<Value>(&plain).unwrap()
    };

    let a = api.create_run("Clean the build", json!({"permission_mode": "ask"})).await;
    m.claim().await;
    let first = m.ask(&a, "Bash", json!({"command": "rm -rf build"}), None).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let msg = next_push(&mut pushes);
    assert_eq!((msg["reason"].as_str(), msg["title"].as_str()), (Some("approval_needed"), Some("Clean the build")));
    assert_eq!(msg["label"], "Needs your approval");
    assert!(!msg.to_string().contains("rm -rf"), "the tool call stays off the push: {msg}");

    // Another question during the same wait: no second push.
    let second = m.ask(&a, "Bash", json!({"command": "make"}), None).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(pushes.try_recv().is_err(), "one push per wait");

    // Answered, then a new question later: a new wait, a new push.
    api.decide(&a, &first, "approve").await;
    api.decide(&a, &second, "approve").await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(pushes.try_recv().is_err(), "an answer is not pushed");
    let third = m.ask(&a, "Bash", json!({"command": "make test"}), None).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(next_push(&mut pushes)["reason"], "approval_needed");

    // Answered before the push went out: no push.
    env.state.inbox.set_push_delay(Duration::from_millis(1500));
    api.decide(&a, &third, "approve").await;
    let fourth = m.ask(&a, "Bash", json!({"command": "make lint"}), None).await;
    api.decide(&a, &fourth, "deny").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(pushes.try_recv().is_err(), "an approval answered right away is not pushed");

    // Looking at the task (or clearing the inbox) while it waits doesn't hush it: it's still
    // in the inbox, so it's still pushed.
    env.state.inbox.set_push_delay(Duration::from_millis(300));
    let fifth = m.ask(&a, "Bash", json!({"command": "make deploy"}), None).await;
    api.call(Method::POST, &format!("/v1/inbox/{a}/dismiss"), None).await;
    api.call(Method::POST, "/v1/inbox/dismiss-all", None).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(next_push(&mut pushes)["reason"], "approval_needed", "seen, but it still waits on you");
    api.decide(&a, &fifth, "approve").await;
}

/// A stand-in for Apple: records each request's path, headers and body, and says one phone is gone.
async fn fake_apple() -> (String, mpsc::UnboundedReceiver<(String, axum::http::HeaderMap, Value)>) {
    use axum::{extract::OriginalUri, http::HeaderMap, routing::post, Json, Router};
    let (tx, rx) = mpsc::unbounded_channel();
    let app = Router::new().route(
        "/{*path}",
        post(move |uri: OriginalUri, headers: HeaderMap, Json(body): Json<Value>| {
            let tx = tx.clone();
            async move {
                let gone = uri.path().contains("dead");
                let _ = tx.send((uri.path().to_string(), headers, body));
                if gone { (StatusCode::GONE, Json(json!({"reason": "Unregistered"}))) } else { (StatusCode::OK, Json(json!({}))) }
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), rx)
}

#[tokio::test]
async fn phones_get_a_push_through_apple() {
    use p256::pkcs8::{EncodePrivateKey, LineEnding};
    let (apple, mut pushes) = fake_apple().await;
    let pem = p256::SecretKey::random(&mut rand::rngs::OsRng).to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
    let mut apns = sidefleet_server::apns::Apns::new(&pem, "KEY", "TEAM", "xyz.sidefleet.ios").unwrap();
    apns.production_url = format!("{apple}/live");
    apns.sandbox_url = format!("{apple}/sandbox");
    // No VAPID key: phones don't need one.
    let env = TestEnv::start_with(|c| c.apns = Some(apns)).await;
    env.state.inbox.set_push_delay(Duration::from_millis(200));
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    assert_eq!(api.call(Method::GET, "/v1/push", None).await.1["phones"], true);

    let (s, _) = api.call(Method::POST, "/v1/push/phones", Some(json!({"token": "../../etc", "sandbox": false}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // A build signed as another app: Apple would refuse, so the app is told.
    let (s, _) = api.call(Method::POST, "/v1/push/phones", Some(json!({"token": "ab".repeat(32), "app": "com.example.mine"}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (phone, dead) = ("ab".repeat(32), format!("dead{}", "00".repeat(30)));
    for (t, sandbox) in [(&phone, true), (&dead, false)] {
        let (s, v) = api.call(Method::POST, "/v1/push/phones", Some(json!({"token": t, "sandbox": sandbox, "app": "xyz.sidefleet.ios"}))).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
    }

    let a = api.create_run("Clean the build\nwith token sk-live-123", json!({"permission_mode": "ask"})).await;
    m.claim().await;
    m.ask(&a, "Bash", json!({"command": "rm -rf build"}), None).await;
    let mut got = Vec::new();
    for _ in 0..2 {
        got.push(tokio::time::timeout(Duration::from_secs(5), pushes.recv()).await.expect("a push").unwrap());
    }
    got.sort_by(|a, b| b.0.cmp(&a.0));
    let (path, headers, body) = got.remove(0);
    assert_eq!(path, format!("/sandbox/3/device/{phone}"));
    assert_eq!(got[0].0, format!("/live/3/device/{dead}"));
    assert!(headers["authorization"].to_str().unwrap().starts_with("bearer "));
    assert_eq!(headers["apns-topic"], "xyz.sidefleet.ios");
    assert_eq!(headers["apns-push-type"], "alert");
    assert_eq!(headers["apns-collapse-id"], a.as_str());
    assert_eq!(body["aps"]["alert"], json!({"title": "Clean the build…", "body": "Needs your approval"}));
    assert_eq!(body["aps"]["category"], "held");
    assert_eq!(body["aps"]["interruption-level"], "time-sensitive");
    assert_eq!(body["aps"]["badge"], 1);
    assert_eq!(body["id"], a.as_str());
    assert_eq!(body["org"], sidefleet_server::tenancy::DEFAULT_ORG.to_string());
    let text = body.to_string();
    assert!(!text.contains("rm -rf") && !text.contains("sk-live"), "only the title's first line and the reason: {text}");

    // Apple said the second one is gone: it is forgotten.
    let count = || async { sqlx::query_scalar::<_, i64>("SELECT count(*) FROM push_phones").fetch_one(&env.pool).await.unwrap() };
    for _ in 0..50 {
        if count().await == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(count().await, 1);

    // Signed out: nothing more.
    let (s, _) = api.call(Method::DELETE, "/v1/push/phones", Some(json!({"token": phone}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(count().await, 0);
}

#[tokio::test]
async fn phones_are_turned_away_without_an_apple_key() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    assert_eq!(api.call(Method::GET, "/v1/push", None).await.1["phones"], false);
    let (s, _) = api.call(Method::POST, "/v1/push/phones", Some(json!({"token": "ab".repeat(32)}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[tokio::test]
async fn push_is_off_without_a_vapid_key() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    let (_, v) = api.call(Method::GET, "/v1/push", None).await;
    assert_eq!(v, json!({"available": false, "public_key": null, "phones": false}));
    let (_, _, sub) = browser("https://fcm.googleapis.com/fcm/send/x");
    let (s, _) = api.call(Method::POST, "/v1/push/subscriptions", Some(sub)).await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_snoozed_task_stays_out_until_its_time_or_until_something_new_happens() {
    let env = TestEnv::start().await;
    let api = Api::dev(&env);
    let m = Machine::start(&env, WORKER_TOKEN, "box").await;
    let snooze = |id: String, until: Value| {
        let api = &api;
        async move { api.call(Method::POST, &format!("/v1/runs/{id}/snooze"), Some(json!({ "until": until }))).await }
    };
    let in_secs = |s: i64| json!((chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339());
    // The thread's snooze as the list shows it, once the inbox has caught up with the thread's events.
    let snoozed_until = |id: String, want_set: bool| {
        let api = &api;
        async move {
            for _ in 0..50 {
                let (_, v) = api.call(Method::GET, "/v1/runs", None).await;
                let row = v.as_array().unwrap().iter().find(|r| r["id"] == id.as_str()).unwrap().clone();
                if row["snoozed_until"].is_null() != want_set {
                    return row["snoozed_until"].clone();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("snooze of {id} never became {}", if want_set { "set" } else { "unset" });
        }
    };

    // Waiting on you, then snoozed: out of the inbox, still listed with when it comes back.
    let a = api.create_run("Snooze me", json!({})).await;
    m.claim().await;
    m.finish(&a, "succeeded", json!({})).await;
    assert_eq!(ids(&api.inbox().await), [a.as_str()]);
    let r = api.req(Method::GET, "/v1/inbox/events").send().await.unwrap();
    let mut stream = Box::pin(r.bytes_stream());
    let mut buf = String::new();
    assert_eq!(next_inbox(&mut stream, &mut buf, Duration::from_secs(5)).await.unwrap()[0]["id"], a.as_str());
    let (s, v) = snooze(a.clone(), in_secs(2)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["id"], a.as_str());
    assert!(v["snoozed_until"].is_string());
    assert!(api.inbox().await.is_empty());
    assert_eq!(next_inbox(&mut stream, &mut buf, Duration::from_secs(5)).await.unwrap(), json!([]), "it leaves the open page's inbox");
    assert!(snoozed_until(a.clone(), true).await.is_string());
    // When the time comes it is back, and open pages hear so with no event in the thread.
    let items = next_inbox(&mut stream, &mut buf, Duration::from_secs(5)).await.expect("back when the snooze ends");
    assert_eq!(items[0]["id"], a.as_str());
    assert_eq!(ids(&api.inbox().await), [a.as_str()]);

    // Snoozed while it works: finishing is news, so it wakes.
    let b = api.create_run("Tell me when done", json!({"permission_mode": "ask"})).await;
    m.claim().await;
    assert_eq!(snooze(b.clone(), in_secs(3600)).await.0, StatusCode::OK);
    m.finish(&b, "succeeded", json!({})).await;
    assert!(snoozed_until(b.clone(), false).await.is_null());
    assert_eq!(ids(&api.inbox().await), [b.as_str(), a.as_str()]);

    // So does a tool call waiting for approval.
    let reply = api.reply(&b).await;
    assert_eq!(m.claim().await, reply);
    assert_eq!(snooze(b.clone(), in_secs(3600)).await.0, StatusCode::OK);
    snoozed_until(b.clone(), true).await;
    m.ask(&reply, "Bash", json!({"command": "ls"}), Some(60)).await;
    assert!(snoozed_until(b.clone(), false).await.is_null());
    api.call(Method::POST, &format!("/v1/runs/{reply}/stop"), None).await;

    // A reply brings a snoozed thread back at once; so does unsnoozing.
    assert_eq!(snooze(a.clone(), in_secs(3600)).await.0, StatusCode::OK);
    let r2 = api.reply(&a).await;
    assert!(snoozed_until(a.clone(), false).await.is_null());
    api.call(Method::POST, &format!("/v1/runs/{r2}/stop"), None).await;
    assert_eq!(snooze(a.clone(), in_secs(3600)).await.0, StatusCode::OK);
    let (s, v) = snooze(a.clone(), Value::Null).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["snoozed_until"].is_null());

    // Only a time ahead, and not too far ahead.
    assert_eq!(snooze(a.clone(), in_secs(-60)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(snooze(a.clone(), in_secs(400 * 86400)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(snooze(uuid::Uuid::new_v4().to_string(), in_secs(60)).await.0, StatusCode::NOT_FOUND);
}
