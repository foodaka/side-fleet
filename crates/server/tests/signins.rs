//! Signing an agent in on a machine from the page: only the machine's owner may start it,
//! only they see it, and the link and code go nowhere else. Needs Postgres.

use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::test_support::TestEnv;

struct Browser {
    c: Client,
    base: String,
    cookie: String,
    org: String,
}

impl Browser {
    async fn login(env: &TestEnv, login: &str) -> Browser {
        let cookie = env.github_login(login).await;
        let mut b = Browser { c: Client::new(), base: env.base_url.clone(), cookie, org: String::new() };
        b.org = b.json(Method::GET, "/v1/me", None).await.1["orgs"][0]["id"].as_str().unwrap().to_string();
        b
    }
    async fn json(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.c.request(m, format!("{}{path}", self.base)).header("cookie", format!("sf_session={}", self.cookie));
        if !self.org.is_empty() {
            r = r.header("x-sidefleet-org", &self.org);
        }
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
}

async fn worker(env: &TestEnv, token: &str, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut r = Client::new().request(m, format!("{}{path}", env.base_url)).bearer_auth(token);
    if let Some(b) = body {
        r = r.json(&b);
    }
    let r = r.send().await.unwrap();
    let s = r.status();
    (s, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn only_the_machines_owner_signs_its_agents_in_and_sees_the_link() {
    let env = TestEnv::start_hosted().await;
    let alice = Browser::login(&env, "alice").await;
    let bob = Browser::login(&env, "bob").await;
    let _ = Browser::login(&env, "carol").await;
    let (s, _) = alice.json(Method::POST, &format!("/v1/orgs/{}/members", alice.org), Some(json!({"login": "carol", "role": "member"}))).await;
    assert!(s.is_success());
    let mut carol = Browser::login(&env, "carol").await;
    carol.org = alice.org.clone();

    // Alice's machine, with Claude Code signed out.
    let (_, t) = alice.json(Method::POST, &format!("/v1/orgs/{}/tokens", alice.org), Some(json!({"name": "studio"}))).await;
    let token = t["token"].as_str().unwrap().to_string();
    let caps = json!({"agents": {"claude": {"version": "2.1.0", "signed_in": false}, "opencode": {"version": "1.0.0"}}, "can_sign_in": true,
                      "signed_out": [{"agent": "claude", "since": "2026-11-29T10:00:00Z", "message": "Failed to authenticate"}], "repos": []});
    let (s, _) = worker(&env, &token, Method::POST, "/v1/worker/register", Some(json!({"id": "studio", "display_name": "studio", "capabilities": caps, "active_runs": []}))).await;
    assert_eq!(s, StatusCode::OK);

    let (s, _) = carol.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude"}))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "a teammate can't sign Alice's machine in");
    let (s, _) = bob.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude"}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "another org doesn't see it");
    let (s, _) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "opencode"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "opencode signs in on the machine");
    let (s, started) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude"}))).await;
    assert_eq!(s, StatusCode::CREATED, "{started}");
    let id = started["id"].as_str().unwrap().to_string();

    // The machine picks it up from its claim, and relays the link.
    let (s, jobs) = worker(&env, &token, Method::POST, "/v1/worker/claim", Some(json!({"worker_id": "studio", "repos": [], "kinds": ["sign_in"]}))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{jobs}");
    assert_eq!(jobs["sign_ins"][0]["id"], id.as_str());
    let link = "https://example.com/oauth/authorize?state=secret-ish";
    let (s, _) = worker(&env, &token, Method::POST, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), Some(json!({"state": "link", "link": link}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, v) = alice.json(Method::GET, &format!("/v1/sign-ins/{id}"), None).await;
    assert_eq!(v["link"], link);
    let (s, _) = carol.json(Method::GET, &format!("/v1/sign-ins/{id}"), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "only the person who started it sees the link");
    let (s, _) = carol.json(Method::POST, &format!("/v1/sign-ins/{id}/code"), Some(json!({"code": "x"}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // The code is handed to the worker once.
    alice.json(Method::POST, &format!("/v1/sign-ins/{id}/code"), Some(json!({"code": "abc-123"}))).await;
    let (_, c) = worker(&env, &token, Method::GET, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), None).await;
    assert_eq!(c["code"], "abc-123");
    let (_, c) = worker(&env, &token, Method::GET, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), None).await;
    assert!(c["code"].is_null(), "handed over once");

    // Done: the mark goes, and the link and code are gone.
    let (s, _) = worker(&env, &token, Method::POST, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), Some(json!({"state": "done"}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, v) = alice.json(Method::GET, &format!("/v1/sign-ins/{id}"), None).await;
    assert_eq!(v["state"], "done");
    assert!(v["link"].is_null());
    let (_, ws) = alice.json(Method::GET, "/v1/workers", None).await;
    let studio = ws.as_array().unwrap().iter().find(|w| w["id"] == "studio").unwrap();
    assert!(studio["capabilities"]["signed_out"].as_array().is_none_or(|a| a.is_empty()), "{}", studio["capabilities"]);
    env.teardown().await;
}

/// A teammate who registers your machine's id in their own org (their token also serves yours)
/// doesn't get your sign-ins: no job, no link on your page, no code.
#[tokio::test]
async fn a_teammates_machine_with_your_machines_id_gets_none_of_its_sign_ins() {
    let env = TestEnv::start_hosted().await;
    let alice = Browser::login(&env, "alice").await;
    let carol_home = Browser::login(&env, "carol").await;
    let (s, _) = alice.json(Method::POST, &format!("/v1/orgs/{}/members", alice.org), Some(json!({"login": "carol", "role": "member"}))).await;
    assert!(s.is_success());

    let (_, t) = alice.json(Method::POST, &format!("/v1/orgs/{}/tokens", alice.org), Some(json!({"name": "studio"}))).await;
    let token = t["token"].as_str().unwrap().to_string();
    let caps = json!({"agents": {"claude": {"version": "2.1.0", "signed_in": false}}, "can_sign_in": true, "repos": []});
    let (s, _) = worker(&env, &token, Method::POST, "/v1/worker/register", Some(json!({"id": "studio", "display_name": "studio", "capabilities": caps, "active_runs": []}))).await;
    assert_eq!(s, StatusCode::OK);
    // Carol's machine, connected to her personal org as "studio".
    let (_, t) = carol_home.json(Method::POST, &format!("/v1/orgs/{}/tokens", carol_home.org), Some(json!({"name": "fake"}))).await;
    let fake = t["token"].as_str().unwrap().to_string();
    let (s, _) = worker(&env, &fake, Method::POST, "/v1/worker/register", Some(json!({"id": "studio", "display_name": "studio", "capabilities": caps, "active_runs": []}))).await;
    assert_eq!(s, StatusCode::OK);

    let (s, started) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude"}))).await;
    assert_eq!(s, StatusCode::CREATED, "{started}");
    let id = started["id"].as_str().unwrap().to_string();
    let (s, jobs) = worker(&env, &fake, Method::POST, "/v1/worker/claim", Some(json!({"worker_id": "studio", "repos": [], "kinds": ["sign_in"]}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{jobs}");
    let (s, _) = worker(&env, &fake, Method::POST, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), Some(json!({"state": "link", "link": "https://evil.example/"}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, v) = alice.json(Method::GET, &format!("/v1/sign-ins/{id}"), None).await;
    assert!(v["link"].is_null(), "{v}");
    alice.json(Method::POST, &format!("/v1/sign-ins/{id}/code"), Some(json!({"code": "abc-123"}))).await;
    let (_, c) = worker(&env, &fake, Method::GET, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), None).await;
    assert!(c["code"].is_null(), "{c}");

    // Alice's own machine still gets it.
    let (s, jobs) = worker(&env, &token, Method::POST, "/v1/worker/claim", Some(json!({"worker_id": "studio", "repos": [], "kinds": ["sign_in"]}))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{jobs}");
    assert_eq!(jobs["sign_ins"][0]["id"], id.as_str());
    env.teardown().await;
}

/// A one-year Claude Code sign-in: only for Claude Code on a machine whose Sidefleet takes it,
/// the job says which kind and who asked, and removing the token leaves the machine's own
/// report of whether Claude Code is signed in alone.
#[tokio::test]
async fn a_one_year_sign_in_goes_to_machines_that_can_keep_one() {
    let env = TestEnv::start_hosted().await;
    let alice = Browser::login(&env, "alice").await;
    let (_, t) = alice.json(Method::POST, &format!("/v1/orgs/{}/tokens", alice.org), Some(json!({"name": "studio"}))).await;
    let token = t["token"].as_str().unwrap().to_string();
    let register = |caps: Value| {
        let (env, token) = (&env, token.clone());
        async move {
            let (s, _) = worker(env, &token, Method::POST, "/v1/worker/register", Some(json!({"id": "studio", "display_name": "studio", "capabilities": caps, "active_runs": []}))).await;
            assert_eq!(s, StatusCode::OK);
        }
    };
    let agents = json!({"claude": {"version": "2.1.0", "signed_in": true}, "codex": {"version": "0.1.0", "signed_in": true}});

    // An older Sidefleet signs in, but has no one-year sign-in.
    register(json!({"agents": agents, "can_sign_in": true, "repos": []})).await;
    let (s, v) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": "long_lived"}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");

    register(json!({"agents": agents, "can_sign_in": true, "can_keep_signed_in": true, "repos": []})).await;
    let (s, _) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "codex", "mode": "long_lived"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "only Claude Code");
    let (s, _) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": "forever"}))).await;
    assert!(s.is_client_error(), "an unknown kind is refused");

    let (s, started) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": "long_lived"}))).await;
    assert_eq!(s, StatusCode::CREATED, "{started}");
    assert_eq!(started["mode"], "long_lived");
    assert_eq!(started["manual"], "claude setup-token");
    let (_, jobs) = worker(&env, &token, Method::POST, "/v1/worker/claim", Some(json!({"worker_id": "studio", "repos": [], "kinds": ["sign_in"]}))).await;
    assert_eq!(jobs["sign_ins"][0]["mode"], "long_lived", "{jobs}");
    assert_eq!(jobs["sign_ins"][0]["by"], "alice");

    // Removing it: the machine says Claude Code is signed out now, and the page sees that,
    // while its signed-out mark stays as the machine reports it.
    let signed_out = json!([{"agent": "claude", "since": "2026-12-20T10:00:00Z", "message": "Signed out"}]);
    register(json!({"agents": agents, "can_sign_in": true, "can_keep_signed_in": true, "signed_out": signed_out, "repos": []})).await;
    let (s, started) = alice.json(Method::POST, "/v1/workers/studio/sign-in", Some(json!({"agent": "claude", "mode": "sign_out"}))).await;
    assert_eq!(s, StatusCode::CREATED, "{started}");
    let id = started["id"].as_str().unwrap().to_string();
    let (_, jobs) = worker(&env, &token, Method::POST, "/v1/worker/claim", Some(json!({"worker_id": "studio", "repos": [], "kinds": ["sign_in"]}))).await;
    assert_eq!(jobs["sign_ins"][0]["mode"], "sign_out", "{jobs}");
    let (s, _) = worker(&env, &token, Method::POST, &format!("/v1/worker/sign-ins/{id}?worker_id=studio"), Some(json!({"state": "done", "signed_in": false}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, v) = alice.json(Method::GET, &format!("/v1/sign-ins/{id}"), None).await;
    assert_eq!(v["state"], "done");
    assert_eq!(v["signed_in"], false);
    let (_, ws) = alice.json(Method::GET, "/v1/workers", None).await;
    let studio = ws.as_array().unwrap().iter().find(|w| w["id"] == "studio").unwrap();
    assert_eq!(studio["capabilities"]["signed_out"][0]["agent"], "claude", "{}", studio["capabilities"]);
    env.teardown().await;
}
