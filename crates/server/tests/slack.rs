//! Slack approvals: a held command goes to a Slack channel with Approve and Deny buttons, and a
//! press comes back signed with the Slack app's signing secret and decides it as the connection.
//! A local server stands in for hooks.slack.com; nothing leaves localhost. Needs Postgres
//! (docker compose up -d).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::chat_updates::{hex, hmac_sha256};
use sidefleet_server::test_support::TestEnv;
use uuid::Uuid;

const SECRET: &str = "8f742231b10e8888abcd99yyyzzz85a5";

/// A signed-in browser.
struct Browser {
    c: Client,
    base: String,
    cookie: String,
    org: Option<String>,
}

impl Browser {
    async fn login(env: &TestEnv, login: &str) -> Browser {
        let cookie = env.github_login(login).await;
        Browser { c: Client::new(), base: env.base_url.clone(), cookie, org: None }
    }
    async fn json(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.c.request(m, format!("{}{}", self.base, path)).header("cookie", format!("sf_session={}", self.cookie));
        if let Some(o) = &self.org {
            r = r.header("x-sidefleet-org", o);
        }
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn org_id(&self) -> String {
        self.json(Method::GET, "/v1/me", None).await.1["orgs"][0]["id"].as_str().unwrap().to_string()
    }
    async fn mint(&self, name: &str, scope: &str) -> String {
        let (s, v) = self.json(Method::POST, "/v1/api-tokens", Some(json!({"name": name, "scope": scope}))).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        v["id"].as_str().unwrap().to_string()
    }
    async fn updates(&self, id: &str, body: Value) -> (StatusCode, Value) {
        self.json(Method::PUT, &format!("/v1/api-tokens/{id}/updates"), Some(body)).await
    }
}

/// A machine in one org, with one repo.
struct Worker {
    c: Client,
    base: String,
    token: String,
}

impl Worker {
    async fn start(env: &TestEnv, owner: &Browser, org: &str) -> Worker {
        let (s, v) = owner.json(Method::POST, &format!("/v1/orgs/{org}/tokens"), Some(json!({"name": "mac"}))).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let w = Worker { c: Client::new(), base: env.base_url.clone(), token: v["token"].as_str().unwrap().to_string() };
        let reg = json!({"id": "mac", "display_name": "Mac mini", "capabilities": {"repos": [{"name": "shop", "path": "/tmp/shop", "id": ""}], "agents": {"claude": {"version": "1", "signed_in": true}}}, "active_runs": []});
        assert_eq!(w.call(Method::POST, "/v1/worker/register", Some(reg)).await.0, StatusCode::OK);
        w
    }
    async fn call(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.c.request(m, format!("{}{}", self.base, path)).bearer_auth(&self.token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    /// Start a task on the page and claim it here.
    async fn running(&self, b: &Browser, task: &str) -> String {
        let (s, r) = b.json(Method::POST, "/v1/runs", Some(json!({"task": task, "model": "claude-sonnet-5-5", "repo": "shop"}))).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{r}");
        let (s, c) = self.call(Method::POST, "/v1/worker/claim", Some(json!({"worker_id": "mac", "repos": ["shop"], "busy_repos": []}))).await;
        assert_eq!(s, StatusCode::OK, "{c}");
        r["id"].as_str().unwrap().to_string()
    }
    /// The agent asks to run `command` ("Ask me").
    async fn ask(&self, run: &str, command: &str) -> String {
        let (s, a) = self.call(Method::POST, &format!("/v1/worker/runs/{run}/approvals?worker_id=mac"), Some(json!({"tool_name": "Bash", "input": {"command": command}}))).await;
        assert_eq!(s, StatusCode::CREATED, "{a}");
        a["id"].as_str().unwrap().to_string()
    }
    async fn status(&self, run: &str, approval: &str) -> String {
        let (s, v) = self.call(Method::GET, &format!("/v1/worker/runs/{run}/approvals/{approval}"), None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["status"].as_str().unwrap().to_string()
    }
}

/// Stands in for hooks.slack.com: records the path and JSON of each request, answers 200 `ok`.
#[derive(Clone)]
struct FakeSlack {
    url: String,
    got: Arc<Mutex<Vec<(String, Value)>>>,
}

impl FakeSlack {
    async fn start() -> FakeSlack {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: axum::body::Bytes| {
            let g = g.clone();
            async move {
                g.lock().unwrap().push((uri.path().to_string(), serde_json::from_slice(&body).unwrap_or(Value::Null)));
                "ok"
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        sidefleet_server::slack::allow_hooks_origin(&url);
        FakeSlack { url, got }
    }
    fn webhook(&self) -> String {
        format!("{}/services/T0001/B0001/made-up-webhook", self.url)
    }
    fn count(&self) -> usize {
        self.got.lock().unwrap().len()
    }
    /// The `n`th request, waiting up to 5 s for it.
    async fn nth(&self, n: usize) -> (String, Value) {
        for _ in 0..100 {
            if let Some(r) = self.got.lock().unwrap().get(n) {
                return r.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no request #{n} arrived; got {:?}", self.got.lock().unwrap());
    }
    /// Nothing more than `n` requests arrived in a moment.
    async fn stays_at(&self, n: usize) {
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(self.count(), n, "{:?}", self.got.lock().unwrap());
    }
}

/// A button press as Slack sends it: the form-encoded payload, signed with `secret` at `ts`.
async fn press(env: &TestEnv, secret: &str, ts: i64, action: &str, value: &str, response_url: &str) -> (StatusCode, String) {
    let payload = json!({
        "type": "block_actions",
        "user": {"id": "U0ALICE", "username": "alice"},
        "actions": [{"type": "button", "action_id": action, "value": value}],
        "response_url": response_url,
    });
    let body = serde_urlencoded::to_string([("payload", payload.to_string())]).unwrap();
    let sig = format!("v0={}", hex(&hmac_sha256(secret.as_bytes(), format!("v0:{ts}:{body}").as_bytes())));
    let r = Client::new()
        .post(format!("{}/v1/slack/actions", env.base_url))
        .header("content-type", "application/x-www-form-urlencoded")
        .header("x-slack-request-timestamp", ts.to_string())
        .header("x-slack-signature", sig)
        .body(body)
        .send()
        .await
        .unwrap();
    let s = r.status();
    (s, r.text().await.unwrap())
}

/// What the Approve and Deny buttons of a request carry.
fn buttons_value(msg: &Value) -> String {
    msg["blocks"][2]["elements"][0]["value"].as_str().unwrap_or_else(|| panic!("no buttons in {msg}")).to_string()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[tokio::test]
async fn approvals_arrive_in_slack_and_its_buttons_decide_them() {
    let env = TestEnv::start_hosted().await;
    let slack = FakeSlack::start().await;
    let alice = Browser::login(&env, "alice").await;
    let org = alice.org_id().await;
    let w = Worker::start(&env, &alice, &org).await;
    let id = alice.mint("Slack", "full").await;
    let tasks_only = alice.mint("Slack", "tasks").await;

    // Setting up: a Slack webhook URL, the signing secret, and access to approve.
    let (s, v) = alice.updates(&id, json!({"kind": "slack", "url": slack.webhook()})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "no secret: {v}");
    assert!(v["error"].as_str().unwrap().contains("signing secret"), "{v}");
    for url in [format!("{}/commands/x", slack.url), "https://example.com/services/T0/B0/x".into(), "https://hooks.slack.com.example.com/services/x".into()] {
        let (s, v) = alice.updates(&id, json!({"kind": "slack", "url": url, "secret": SECRET})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{url}: {v}");
    }
    let (s, v) = alice.updates(&tasks_only, json!({"kind": "slack", "url": slack.webhook(), "secret": SECRET})).await;
    assert_eq!((s, v["error"].as_str().unwrap()), (StatusCode::BAD_REQUEST, "A Slack connection needs \"Run tasks and approve commands\" access to approve from Slack."));
    let (s, v) = alice.updates(&id, json!({"kind": "slack", "url": slack.webhook(), "secret": SECRET, "all_tasks": false})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v.get("secret").is_none(), "never echoed: {v}");
    assert_eq!(v["updates"]["kind"], "slack");
    assert_eq!(v["updates"]["all_tasks"], true, "a Slack connection never starts a task, so it hears every one");
    let (_, list) = alice.json(Method::GET, "/v1/api-tokens", None).await;
    assert!(!list.to_string().contains(SECRET), "{list}");

    // The test message.
    assert_eq!(alice.json(Method::POST, &format!("/v1/api-tokens/{id}/updates/test"), None).await.0, StatusCode::OK);
    let (path, body) = slack.nth(0).await;
    assert_eq!(path, "/services/T0001/B0001/made-up-webhook");
    assert_eq!(body, json!({"text": "Sidefleet is connected. Approval requests will show up here with Approve and Deny."}));

    // A held command: one message, whose buttons carry the connection, the run and the approval.
    let run = w.running(&alice, "Fix the checkout bug").await;
    let a1 = w.ask(&run, "pnpm test").await;
    let (_, msg) = slack.nth(1).await;
    println!("What Slack received for an approval request:\n{}", serde_json::to_string_pretty(&msg).unwrap());
    let section = msg["blocks"][0]["text"]["text"].as_str().unwrap();
    assert!(section.contains("*Fix the checkout bug* in shop wants to use Bash:\n```pnpm test```"), "{section}");
    let value = buttons_value(&msg);
    assert!(value.starts_with(&format!("{id}:{run}:{a1}:")), "{value}");
    let buttons = &msg["blocks"][2]["elements"];
    assert_eq!((buttons[0]["action_id"].as_str(), buttons[0]["value"].as_str()), (Some("sf_approve"), Some(value.as_str())));
    assert_eq!((buttons[1]["action_id"].as_str(), buttons[1]["value"].as_str()), (Some("sf_deny"), Some(value.as_str())));
    slack.stays_at(2).await;

    // Approve: the machine's poll sees it, and the message is replaced with who did it.
    let reply = format!("{}/actions/T0001/1/made-up", slack.url);
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &value, &reply).await, (StatusCode::OK, String::new()));
    assert_eq!(w.status(&run, &a1).await, "approved");
    let (path, body) = slack.nth(2).await;
    assert_eq!(path, "/actions/T0001/1/made-up");
    assert_eq!(body, json!({"replace_original": true, "text": "Approved by <@U0ALICE> in Slack: `pnpm test`"}));
    // Slack decided it, so Slack isn't told again that it was decided.
    slack.stays_at(3).await;
    // The audit trail says the connection decided it, as for any API token.
    let (_, list) = alice.json(Method::GET, &format!("/v1/runs/{run}/approvals"), None).await;
    assert_eq!(list[0]["decided_by"], "alice");

    // Deny.
    let a2 = w.ask(&run, "rm -rf node_modules").await;
    let value2 = buttons_value(&slack.nth(3).await.1);
    assert_eq!(press(&env, SECRET, now(), "sf_deny", &value2, &reply).await.0, StatusCode::OK);
    assert_eq!(w.status(&run, &a2).await, "denied");
    assert_eq!(slack.nth(4).await.1["text"], "Denied by <@U0ALICE> in Slack: `rm -rf node_modules`");

    // Refused, and nothing changes: a bad signature, a stale or future timestamp, an unknown connection.
    let a3 = w.ask(&run, "psql -c 'select 1'").await;
    let value3 = buttons_value(&slack.nth(5).await.1);
    let tag3 = value3.rsplit(':').next().unwrap().to_string();
    let refused = (StatusCode::UNAUTHORIZED, String::new());
    assert_eq!(press(&env, "not-the-signing-secret-at-all", now(), "sf_approve", &value3, &reply).await, refused);
    assert_eq!(press(&env, SECRET, now() - 301, "sf_approve", &value3, &reply).await, refused);
    assert_eq!(press(&env, SECRET, now() + 301, "sf_approve", &value3, &reply).await, refused);
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &format!("{}:{run}:{a3}:{tag3}", Uuid::new_v4()), &reply).await, refused);
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &format!("{id}:{run}:{a3}"), &reply).await, refused, "no tag");
    // Correctly signed, but the ids with a made-up tag, or another approval's tag: ids seen elsewhere aren't enough.
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &format!("{id}:{run}:{a3}:{}", "0".repeat(32)), &reply).await, refused);
    let tag1 = value.rsplit(':').next().unwrap();
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &format!("{id}:{run}:{a3}:{tag1}"), &reply).await, refused);
    assert_eq!(press(&env, SECRET, now(), "other_button", &value3, &reply).await, refused);
    // A connection whose kind isn't slack, signed with its own secret.
    let hook = alice.mint("Watcher", "full").await;
    let (_, v) = alice.updates(&hook, json!({"kind": "webhook", "url": format!("{}/hook", slack.url)})).await;
    let hook_secret = v["secret"].as_str().unwrap().to_string();
    assert_eq!(press(&env, &hook_secret, now(), "sf_approve", &format!("{hook}:{run}:{a3}:{tag3}"), &reply).await, refused);
    // A revoked Slack connection, signed with its own secret.
    let old = alice.mint("Slack", "full").await;
    let old_secret = "an-older-slack-signing-secret";
    assert_eq!(alice.updates(&old, json!({"kind": "slack", "url": slack.webhook(), "secret": old_secret})).await.0, StatusCode::OK);
    assert_eq!(alice.json(Method::DELETE, &format!("/v1/api-tokens/{old}"), None).await.0, StatusCode::OK);
    assert_eq!(press(&env, old_secret, now(), "sf_approve", &format!("{old}:{run}:{a3}:{tag3}"), &reply).await, refused);
    assert_eq!(w.status(&run, &a3).await, "pending");
    slack.stays_at(6).await;

    // An approval in another org, named by a correctly signed press: not found, nothing changes.
    let bob = Browser::login(&env, "bob").await;
    let bob_org = bob.org_id().await;
    let bw = Worker::start(&env, &bob, &bob_org).await;
    let bob_run = bw.running(&bob, "Bob's task").await;
    let bob_a = bw.ask(&bob_run, "cat ~/.ssh/id_ed25519").await;
    // The strongest case: a press with a valid tag for these ids (computed here from the stored key).
    let key: String = sqlx::query_scalar("SELECT token_hash FROM api_tokens WHERE id = $1").bind(Uuid::parse_str(&id).unwrap()).fetch_one(&env.pool).await.unwrap();
    let forged = sidefleet_server::slack::tag(&key, id.parse().unwrap(), bob_run.parse().unwrap(), bob_a.parse().unwrap());
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &format!("{id}:{bob_run}:{bob_a}:{forged}"), &reply).await.0, StatusCode::OK);
    assert_eq!(slack.nth(6).await.1["text"], "Not approved: run not found.");
    assert_eq!(bw.status(&bob_run, &bob_a).await, "pending");

    // Decided on the page first: Slack hears who decided it, and a late press says so and changes nothing.
    assert_eq!(alice.json(Method::POST, &format!("/v1/runs/{run}/approvals/{a3}/deny"), None).await.0, StatusCode::OK);
    assert_eq!(slack.nth(7).await.1, json!({"text": "Denied by alice on the page: `psql -c 'select 1'`"}));
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &value3, &reply).await.0, StatusCode::OK);
    assert_eq!(slack.nth(8).await.1["text"], "Not approved: this tool call was already denied.");
    assert_eq!(w.status(&run, &a3).await, "denied");
    slack.stays_at(9).await;

    // Slack gets approvals only: a finished task isn't sent.
    assert_eq!(w.call(Method::POST, &format!("/v1/worker/runs/{run}/finish?worker_id=mac"), Some(json!({"status": "succeeded"}))).await.0, StatusCode::OK);
    slack.stays_at(9).await;

    // Switching the connection to another kind makes a new secret: the Slack one is never handed back.
    let (_, v) = alice.updates(&id, json!({"kind": "webhook", "url": format!("{}/hook", slack.url)})).await;
    assert_ne!(v["secret"], SECRET);
    env.teardown().await;
}

#[tokio::test]
async fn a_member_cant_decide_a_policy_hold_from_slack() {
    let env = TestEnv::start_hosted().await;
    let slack = FakeSlack::start().await;
    let alice = Browser::login(&env, "alice").await;
    let org = alice.org_id().await;
    // Bob joins Alice's org as a member, and connects Slack there.
    let (s, inv) = alice.json(Method::POST, &format!("/v1/orgs/{org}/invites"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::CREATED, "{inv}");
    let mut bob = Browser::login(&env, "bob").await;
    let (s, v) = bob.json(Method::POST, &format!("/v1/invites/{}/accept", inv["code"].as_str().unwrap()), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    bob.org = Some(org.clone());
    let id = bob.mint("Slack", "full").await;
    let (s, v) = bob.updates(&id, json!({"kind": "slack", "url": slack.webhook(), "secret": SECRET})).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    // The org holds production data access for approval; Alice's machine asks.
    let (s, v) = alice.json(Method::PUT, "/v1/control/mode", Some(json!({"mode": "balanced"}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let w = Worker::start(&env, &alice, &org).await;
    let run = w.running(&alice, "Migrate the invoices table").await;
    let (s, v) = w
        .call(Method::POST, &format!("/v1/worker/runs/{run}/policy?worker_id=mac"), Some(json!({"tool_name": "Bash", "input": {"command": "psql \"$PROD_DB\" -f migrations/0142.sql"}, "workdir": "/tmp/shop", "timeout_secs": 600})))
        .await;
    assert_eq!((s, v["decision"].as_str()), (StatusCode::OK, Some("require_approval")), "{v}");
    let approval = v["approval"]["id"].as_str().unwrap().to_string();

    // Bob's Slack is neither an org owner nor the agent's owner: refused, still pending.
    let value = loop {
        let got = slack.got.lock().unwrap().iter().find(|(_, b)| b["blocks"].is_array()).cloned();
        if let Some((_, b)) = got {
            break buttons_value(&b);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(value.starts_with(&format!("{id}:{run}:{approval}:")), "{value}");
    let reply = format!("{}/actions/T0001/2/made-up", slack.url);
    assert_eq!(press(&env, SECRET, now(), "sf_approve", &value, &reply).await.0, StatusCode::OK);
    let text = loop {
        let got = slack.got.lock().unwrap().iter().find(|(p, _)| p.starts_with("/actions/")).cloned();
        if let Some((_, b)) = got {
            break b["text"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(text, "Not approved: only org owners and the agent's owner can decide what a policy holds for approval.");
    assert_eq!(w.status(&run, &approval).await, "pending");
    env.teardown().await;
}
