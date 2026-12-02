//! Plan entitlements: with SIDEFLEET_PLAN_GATES on, Balanced and Strict, new custom
//! policies and audit export are refused (402) for hosted orgs that aren't on the
//! Team plan. Off, nothing changes. Needs Postgres (docker compose up -d).

use std::sync::atomic::Ordering;

use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::test_support::{TestEnv, DEV_KEY};

/// A signed-in browser in its own personal org.
struct Browser {
    c: Client,
    base: String,
    cookie: String,
}

impl Browser {
    async fn login(env: &TestEnv, login: &str) -> Browser {
        Browser { c: Client::new(), base: env.base_url.clone(), cookie: env.github_login(login).await }
    }
    async fn call(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.c.request(m, format!("{}{path}", self.base)).header("cookie", format!("sf_session={}", self.cookie));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn status(&self, m: Method, path: &str) -> StatusCode {
        self.c.request(m, format!("{}{path}", self.base)).header("cookie", format!("sf_session={}", self.cookie)).send().await.unwrap().status()
    }
    async fn set_mode(&self, mode: &str) -> (StatusCode, Value) {
        self.call(Method::PUT, "/v1/control/mode", Some(json!({"mode": mode}))).await
    }
    async fn mode(&self) -> Value {
        let (s, v) = self.call(Method::GET, "/v1/control/mode", None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    async fn new_policy(&self) -> (StatusCode, Value) {
        self.call(Method::POST, "/v1/policies", Some(json!({"name": "No pushes", "scope": "org", "tools": ["git.push"], "decision": "deny", "priority": 30}))).await
    }
}

fn entitled(yes: bool) -> Value {
    json!({"enforcement": yes, "custom_policies": yes, "audit_export": yes})
}

#[tokio::test]
async fn gates_off_changes_nothing() {
    let env = TestEnv::start_hosted().await;
    assert!(!env.state.plan_gates.load(Ordering::Relaxed), "off unless SIDEFLEET_PLAN_GATES is set");
    let alice = Browser::login(&env, "alice").await;

    let (s, v) = alice.set_mode("balanced").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["mode"], "balanced");
    assert_eq!(v["plan"], "free");
    assert_eq!(v["entitlements"], entitled(true));
    assert_eq!(alice.new_policy().await.0, StatusCode::CREATED);
    assert_eq!(alice.status(Method::GET, "/v1/audit/export?format=csv").await, StatusCode::OK);
    assert_eq!(alice.mode().await["entitlements"], entitled(true));
    env.teardown().await;
}

#[tokio::test]
async fn gates_on_refuse_free_orgs_until_they_are_on_team() {
    let env = TestEnv::start_hosted().await;
    let alice = Browser::login(&env, "alice").await;
    let bob = Browser::login(&env, "bob").await;
    // Bob chose Balanced before the gates went on.
    assert_eq!(bob.set_mode("balanced").await.0, StatusCode::OK);
    env.state.plan_gates.store(true, Ordering::Relaxed);

    let m = alice.mode().await;
    assert_eq!(m["plan"], "free");
    assert_eq!(m["entitlements"], entitled(false));

    // Balanced and Strict: refused, and the stored mode stays.
    for mode in ["balanced", "strict"] {
        let (s, v) = alice.set_mode(mode).await;
        assert_eq!(s, StatusCode::PAYMENT_REQUIRED, "{mode}: {v}");
        assert!(v["error"].as_str().unwrap().contains("Team plan"), "{v}");
    }
    assert_eq!(alice.mode().await["mode"], "off");
    let (s, v) = alice.set_mode("watch").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["entitlements"], entitled(false), "PUT answers the entitlements too");
    assert_eq!(alice.mode().await["mode"], "watch");

    // An org already enforcing keeps its mode, can apply it again, and can leave it.
    assert_eq!(bob.mode().await["mode"], "balanced", "the plan never changes the stored mode");
    assert_eq!(bob.set_mode("balanced").await.0, StatusCode::OK);
    assert_eq!(bob.set_mode("strict").await.0, StatusCode::PAYMENT_REQUIRED, "but can't switch to the other one");
    assert_eq!(bob.set_mode("watch").await.0, StatusCode::OK);
    assert_eq!(bob.set_mode("balanced").await.0, StatusCode::PAYMENT_REQUIRED, "and can't come back");

    // Custom policies: only creating one is refused.
    let (s, v) = alice.new_policy().await;
    assert_eq!(s, StatusCode::PAYMENT_REQUIRED, "{v}");
    assert!(v["error"].as_str().unwrap().contains("Team plan"), "{v}");
    let (s, list) = alice.call(Method::GET, "/v1/policies", None).await;
    assert_eq!(s, StatusCode::OK);
    let seeded = list.as_array().unwrap().first().expect("Watch only seeds policies")["id"].as_str().unwrap().to_string();
    let (s, v) = alice.call(Method::PATCH, &format!("/v1/policies/{seeded}"), Some(json!({"active": false}))).await;
    assert_eq!(s, StatusCode::OK, "editing stays open: {v}");

    // Audit: export refused, listing and verifying open.
    for format in ["csv", "jsonl"] {
        assert_eq!(alice.status(Method::GET, &format!("/v1/audit/export?format={format}")).await, StatusCode::PAYMENT_REQUIRED);
    }
    let (s, v) = alice.call(Method::GET, "/v1/audit/export", None).await;
    assert!(v["error"].as_str().unwrap().contains("Team plan"), "{s} {v}");
    assert_eq!(alice.status(Method::GET, "/v1/audit").await, StatusCode::OK);
    assert_eq!(alice.status(Method::GET, "/v1/audit/verify").await, StatusCode::OK);

    // Pro doesn't include them either.
    sqlx::query("UPDATE orgs SET plan = 'pro' WHERE slug = 'alice'").execute(&env.pool).await.unwrap();
    assert_eq!(alice.mode().await["entitlements"], entitled(false));
    assert_eq!(alice.set_mode("balanced").await.0, StatusCode::PAYMENT_REQUIRED);

    // Team does.
    sqlx::query("UPDATE orgs SET plan = 'team' WHERE slug = 'alice'").execute(&env.pool).await.unwrap();
    let m = alice.mode().await;
    assert_eq!(m["plan"], "team");
    assert_eq!(m["entitlements"], entitled(true));
    let (s, v) = alice.set_mode("strict").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(alice.new_policy().await.0, StatusCode::CREATED);
    assert_eq!(alice.status(Method::GET, "/v1/audit/export?format=csv").await, StatusCode::OK);
    let me = alice.call(Method::GET, "/v1/me", None).await.1;
    assert_eq!(me["orgs"][0]["limits"], json!({"machines": 50, "parallel_runs": 50}));
    env.teardown().await;
}

/// Self-hosting (the developer key, the default org) is never gated.
#[tokio::test]
async fn the_default_org_is_never_refused() {
    let env = TestEnv::start_hosted().await;
    env.state.plan_gates.store(true, Ordering::Relaxed);
    let c = Client::new();
    let call = |m: Method, path: &str, body: Option<Value>| {
        let mut r = c.request(m, format!("{}{path}", env.base_url)).bearer_auth(DEV_KEY);
        if let Some(b) = body {
            r = r.json(&b);
        }
        r.send()
    };
    let r = call(Method::GET, "/v1/control/mode", None).await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["entitlements"], entitled(true));
    for mode in ["balanced", "strict"] {
        let r = call(Method::PUT, "/v1/control/mode", Some(json!({"mode": mode}))).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{mode}");
    }
    let r = call(Method::POST, "/v1/policies", Some(json!({"name": "No pushes", "scope": "org", "tools": ["git.push"], "decision": "deny", "priority": 30}))).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let r = call(Method::GET, "/v1/audit/export?format=jsonl", None).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    env.teardown().await;
}
