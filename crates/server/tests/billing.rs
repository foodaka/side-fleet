//! Stripe billing: the three developer calls and the signed webhook, against a stand-in for
//! Stripe on localhost. Nothing here talks to the real Stripe. Needs Postgres (docker compose up -d).

use std::sync::{Arc, Mutex};

use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::billing::Stripe;
use sidefleet_server::chat_updates::{hex, hmac_sha256};
use sidefleet_server::test_support::{FakeGithub, TestEnv, DEV_KEY};

const PUBLIC_URL: &str = "https://app.example.test";
const WEBHOOK_SECRET: &str = "whsec_test_billing";

/// One request the fake received: path, Authorization header and the form fields.
#[derive(Clone, Debug)]
struct Sent {
    path: String,
    auth: String,
    form: Vec<(String, String)>,
}

impl Sent {
    fn field(&self, k: &str) -> Option<&str> {
        self.form.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
    }
}

type Log = Arc<Mutex<Vec<Sent>>>;

/// Stripe's Checkout and portal session endpoints, faked: each records the form and answers a URL.
async fn fake_stripe() -> (Stripe, Log) {
    use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
    async fn record(log: &Log, path: &str, h: &HeaderMap, body: &str) {
        let form = reqwest::Url::parse(&format!("http://x/?{body}")).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        let auth = h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        log.lock().unwrap().push(Sent { path: path.into(), auth, form });
    }
    let log: Log = Arc::default();
    let app = Router::new()
        .route("/v1/checkout/sessions", post(|State(log): State<Log>, h: HeaderMap, body: String| async move {
            record(&log, "/v1/checkout/sessions", &h, &body).await;
            Json(json!({ "id": "cs_test_1", "url": "https://checkout.stripe.test/c/pay/cs_test_1" }))
        }))
        .route("/v1/billing_portal/sessions", post(|State(log): State<Log>, h: HeaderMap, body: String| async move {
            record(&log, "/v1/billing_portal/sessions", &h, &body).await;
            Json(json!({ "id": "bps_test_1", "url": "https://billing.stripe.test/p/session/bps_test_1" }))
        }))
        .with_state(log.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let mut stripe = Stripe::new("sk_test_fake".into(), WEBHOOK_SECRET.into(), "price_test_pro".into());
    stripe.api_url = base;
    (stripe, log)
}

async fn start(with_stripe: bool) -> (TestEnv, Log) {
    let gh = FakeGithub::start().await;
    let (stripe, log) = fake_stripe().await;
    let env = TestEnv::start_with(|c| {
        c.github = Some(gh);
        c.public_url = Some(PUBLIC_URL.into());
        c.stripe = with_stripe.then_some(stripe);
    })
    .await;
    (env, log)
}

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
    async fn org(&self) -> (String, String) {
        let (s, v) = self.json(Method::GET, "/v1/me", None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        (v["orgs"][0]["id"].as_str().unwrap().to_string(), v["orgs"][0]["plan"].as_str().unwrap().to_string())
    }
    async fn billing(&self) -> Value {
        let (s, v) = self.json(Method::GET, "/v1/billing", None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    async fn checkout(&self) -> (StatusCode, Value) {
        self.json(Method::POST, "/v1/billing/checkout", Some(json!({"plan": "pro"}))).await
    }
}

fn sign(body: &str, t: i64, secret: &str) -> String {
    format!("t={t},v1={}", hex(&hmac_sha256(secret.as_bytes(), format!("{t}.{body}").as_bytes())))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// POST a webhook with this Stripe-Signature header (None: no header).
async fn post_webhook(env: &TestEnv, body: &str, signature: Option<String>) -> StatusCode {
    let mut r = Client::new().post(format!("{}/v1/billing/webhook", env.base_url)).header("content-type", "application/json").body(body.to_string());
    if let Some(s) = signature {
        r = r.header("stripe-signature", s);
    }
    r.send().await.unwrap().status()
}

async fn send_event(env: &TestEnv, event: &Value) -> StatusCode {
    let body = event.to_string();
    post_webhook(env, &body, Some(sign(&body, now(), WEBHOOK_SECRET))).await
}

fn completed(id: &str, org: &str, customer: &str, sub: &str) -> Value {
    json!({"id": id, "type": "checkout.session.completed", "data": {"object": {
        "object": "checkout.session", "client_reference_id": org, "customer": customer, "subscription": sub, "mode": "subscription",
        "metadata": {"org_id": org}
    }}})
}

fn subscription(id: &str, kind: &str, customer: &str, sub: &str, status: &str) -> Value {
    json!({"id": id, "type": kind, "data": {"object": {"object": "subscription", "id": sub, "customer": customer, "status": status}}})
}

async fn plan_row(env: &TestEnv, org: &str) -> (String, String, Option<String>, Option<String>) {
    sqlx::query_as("SELECT plan, plan_source, stripe_customer_id, stripe_subscription_id FROM orgs WHERE id = $1::uuid")
        .bind(org)
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn stripe_unset_means_no_billing() {
    let (env, log) = start(false).await;
    let alice = Browser::login(&env, "alice").await;
    assert_eq!(alice.billing().await, json!({"enabled": false, "plan": "free", "managed": false}));
    assert_eq!(alice.checkout().await.0, StatusCode::NOT_FOUND);
    assert_eq!(alice.json(Method::POST, "/v1/billing/portal", None).await.0, StatusCode::NOT_FOUND);
    let (org, _) = alice.org().await;
    let ev = completed("evt_unset", &org, "cus_1", "sub_1");
    assert_eq!(send_event(&env, &ev).await, StatusCode::NOT_FOUND);
    assert_eq!(alice.org().await.1, "free");
    assert!(log.lock().unwrap().is_empty());
    env.teardown().await;
}

#[tokio::test]
async fn checkout_for_owners_only() {
    let (env, log) = start(true).await;
    let alice = Browser::login(&env, "alice").await;
    let (org, _) = alice.org().await;
    assert_eq!(alice.billing().await, json!({"enabled": true, "plan": "free", "managed": false}));

    let (s, v) = alice.checkout().await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["url"], "https://checkout.stripe.test/c/pay/cs_test_1");
    let sent = log.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent.path, "/v1/checkout/sessions");
    assert_eq!(sent.auth, "Bearer sk_test_fake");
    assert_eq!(sent.field("mode"), Some("subscription"));
    assert_eq!(sent.field("line_items[0][price]"), Some("price_test_pro"));
    assert_eq!(sent.field("line_items[0][quantity]"), Some("1"));
    assert_eq!(sent.field("client_reference_id"), Some(org.as_str()));
    assert_eq!(sent.field("metadata[org_id]"), Some(org.as_str()));
    assert_eq!(sent.field("subscription_data[metadata][org_id]"), Some(org.as_str()));
    assert_eq!(sent.field("success_url"), Some("https://app.example.test/#/machines?billing=done"));
    assert_eq!(sent.field("cancel_url"), Some("https://app.example.test/#/machines"));
    assert_eq!(sent.field("customer_email"), Some("alice@example.com"));
    assert_eq!(sent.field("customer"), None);

    let (s, _) = alice.json(Method::POST, "/v1/billing/checkout", Some(json!({"plan": "team"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // A member of Alice's org sees the state but can't pay.
    let mut bob = Browser::login(&env, "bob").await;
    let (s, v) = alice.json(Method::POST, &format!("/v1/orgs/{org}/members"), Some(json!({"login": "bob"}))).await;
    assert!(s.is_success(), "{s} {v}");
    bob.org = Some(org.clone());
    assert_eq!(bob.billing().await["enabled"], true);
    assert_eq!(bob.checkout().await.0, StatusCode::FORBIDDEN);
    assert_eq!(bob.json(Method::POST, "/v1/billing/portal", None).await.0, StatusCode::FORBIDDEN);

    // The developer key acts in the default org, which never pays.
    let dev = |path: &str| Client::new().post(format!("{}{path}", env.base_url)).bearer_auth(DEV_KEY);
    assert_eq!(dev("/v1/billing/checkout").json(&json!({"plan": "pro"})).send().await.unwrap().status(), StatusCode::NOT_FOUND);
    let r = Client::new().get(format!("{}/v1/billing", env.base_url)).bearer_auth(DEV_KEY).send().await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["enabled"], false);
    assert_eq!(log.lock().unwrap().len(), 1, "only Alice's checkout reached Stripe");
    env.teardown().await;
}

#[tokio::test]
async fn webhook_sets_and_clears_the_plan() {
    let (env, log) = start(true).await;
    let alice = Browser::login(&env, "alice").await;
    let (org, _) = alice.org().await;

    // Portal before there is a customer.
    assert_eq!(alice.json(Method::POST, "/v1/billing/portal", None).await.0, StatusCode::CONFLICT);

    // Unsigned, wrongly signed and stale deliveries change nothing.
    let ev = completed("evt_paid", &org, "cus_alice", "sub_alice");
    let body = ev.to_string();
    assert_eq!(post_webhook(&env, &body, None).await, StatusCode::BAD_REQUEST);
    assert_eq!(post_webhook(&env, &body, Some(sign(&body, now(), "whsec_wrong"))).await, StatusCode::BAD_REQUEST);
    assert_eq!(post_webhook(&env, &body, Some(sign(&body, now() - 600, WEBHOOK_SECRET))).await, StatusCode::BAD_REQUEST);
    assert_eq!(post_webhook(&env, &body, Some(sign(&body, now() + 600, WEBHOOK_SECRET))).await, StatusCode::BAD_REQUEST);
    let tampered = body.replace("cus_alice", "cus_mallory");
    assert_eq!(post_webhook(&env, &tampered, Some(sign(&body, now(), WEBHOOK_SECRET))).await, StatusCode::BAD_REQUEST);
    assert_eq!(alice.org().await.1, "free");
    let seen: i64 = sqlx::query_scalar("SELECT count(*) FROM billing_events").fetch_one(&env.pool).await.unwrap();
    assert_eq!(seen, 0, "a refused delivery isn't recorded, so Stripe's retry still counts");

    // Signed, but not a session this control plane made (a Payment Link can set
    // client_reference_id from its URL, not our metadata): ignored.
    let mut link = completed("evt_link", &org, "cus_link", "sub_link");
    link["data"]["object"]["metadata"] = json!({});
    assert_eq!(send_event(&env, &link).await, StatusCode::OK);
    let mut one_off = completed("evt_payment", &org, "cus_link", "sub_link");
    one_off["data"]["object"]["mode"] = json!("payment");
    assert_eq!(send_event(&env, &one_off).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "free");

    // Signed: Pro, and /v1/me says so.
    assert_eq!(send_event(&env, &ev).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "pro");
    assert_eq!(plan_row(&env, &org).await, ("pro".into(), "stripe".into(), Some("cus_alice".into()), Some("sub_alice".into())));
    assert_eq!(alice.billing().await, json!({"enabled": true, "plan": "pro", "managed": true}));

    // The same event again is skipped: put the plan back by hand and it stays there.
    sqlx::query("UPDATE orgs SET plan = 'free' WHERE id = $1::uuid").bind(&org).execute(&env.pool).await.unwrap();
    assert_eq!(send_event(&env, &ev).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "free");
    sqlx::query("UPDATE orgs SET plan = 'pro' WHERE id = $1::uuid").bind(&org).execute(&env.pool).await.unwrap();

    // Paying twice is refused; the portal opens for the customer.
    assert_eq!(alice.checkout().await.0, StatusCode::CONFLICT);
    let (s, v) = alice.json(Method::POST, "/v1/billing/portal", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["url"], "https://billing.stripe.test/p/session/bps_test_1");
    let sent = log.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent.path, "/v1/billing_portal/sessions");
    assert_eq!(sent.field("customer"), Some("cus_alice"));
    assert_eq!(sent.field("return_url"), Some("https://app.example.test/#/machines"));

    // Events Sidefleet doesn't act on, and ones about another subscription, change nothing.
    assert_eq!(send_event(&env, &json!({"id": "evt_inv", "type": "invoice.paid", "data": {"object": {}}})).await, StatusCode::OK);
    let other = subscription("evt_old", "customer.subscription.deleted", "cus_alice", "sub_older", "canceled");
    assert_eq!(send_event(&env, &other).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "pro");

    // Unpaid lapses to free; paid again is Pro again.
    let s1 = subscription("evt_unpaid", "customer.subscription.updated", "cus_alice", "sub_alice", "unpaid");
    assert_eq!(send_event(&env, &s1).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "free");
    let s2 = subscription("evt_active", "customer.subscription.updated", "cus_alice", "sub_alice", "active");
    assert_eq!(send_event(&env, &s2).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "pro");
    let s3 = subscription("evt_pastdue", "customer.subscription.updated", "cus_alice", "sub_alice", "past_due");
    assert_eq!(send_event(&env, &s3).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "pro");

    // Cancelled for good: free, the subscription forgotten, the customer kept for the portal.
    let gone = subscription("evt_gone", "customer.subscription.deleted", "cus_alice", "sub_alice", "canceled");
    assert_eq!(send_event(&env, &gone).await, StatusCode::OK);
    assert_eq!(plan_row(&env, &org).await, ("free".into(), "stripe".into(), Some("cus_alice".into()), None));
    assert_eq!(alice.billing().await, json!({"enabled": true, "plan": "free", "managed": true}));

    // A signed event naming no org we know, or the default org, is accepted and ignored.
    let stray = completed("evt_stray", "00000000-0000-0000-0000-000000000001", "cus_x", "sub_x");
    assert_eq!(send_event(&env, &stray).await, StatusCode::OK);
    let junk = completed("evt_junk", "not-a-uuid", "cus_y", "sub_y");
    assert_eq!(send_event(&env, &junk).await, StatusCode::OK);
    let customer: Option<String> = sqlx::query_scalar("SELECT stripe_customer_id FROM orgs WHERE id = '00000000-0000-0000-0000-000000000001'").fetch_one(&env.pool).await.unwrap();
    assert_eq!(customer, None);
    env.teardown().await;
}

#[tokio::test]
async fn operator_plans_are_never_lowered() {
    let (env, _log) = start(true).await;
    let alice = Browser::login(&env, "alice").await;
    let (org, _) = alice.org().await;
    sqlx::query("UPDATE orgs SET plan = 'pro', plan_source = 'operator', stripe_customer_id = 'cus_op', stripe_subscription_id = 'sub_op' WHERE id = $1::uuid")
        .bind(&org)
        .execute(&env.pool)
        .await
        .unwrap();
    let ev = subscription("evt_op1", "customer.subscription.updated", "cus_op", "sub_op", "canceled");
    assert_eq!(send_event(&env, &ev).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "pro");
    let ev = subscription("evt_op2", "customer.subscription.deleted", "cus_op", "sub_op", "canceled");
    assert_eq!(send_event(&env, &ev).await, StatusCode::OK);
    assert_eq!(plan_row(&env, &org).await, ("pro".into(), "operator".into(), Some("cus_op".into()), None));
    env.teardown().await;
}

#[tokio::test]
async fn webhook_never_takes_over_or_jumps_ahead() {
    let (env, _log) = start(true).await;
    let alice = Browser::login(&env, "alice").await;
    let (org, _) = alice.org().await;

    // Paid by a method that settles later: the ids are kept, the plan waits for the subscription.
    let mut later = completed("evt_later", &org, "cus_alice", "sub_alice");
    later["data"]["object"]["payment_status"] = json!("unpaid");
    assert_eq!(send_event(&env, &later).await, StatusCode::OK);
    assert_eq!(plan_row(&env, &org).await, ("free".into(), "operator".into(), Some("cus_alice".into()), Some("sub_alice".into())));
    let cleared = subscription("evt_cleared", "customer.subscription.updated", "cus_alice", "sub_alice", "active");
    assert_eq!(send_event(&env, &cleared).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "pro");

    // Another customer's checkout naming this org, or a second subscription, changes nothing.
    let takeover = completed("evt_takeover", &org, "cus_mallory", "sub_mallory");
    assert_eq!(send_event(&env, &takeover).await, StatusCode::OK);
    let second = completed("evt_second", &org, "cus_alice", "sub_second");
    assert_eq!(send_event(&env, &second).await, StatusCode::OK);
    assert_eq!(plan_row(&env, &org).await, ("pro".into(), "stripe".into(), Some("cus_alice".into()), Some("sub_alice".into())));

    // Paused is not paid.
    let paused = subscription("evt_paused", "customer.subscription.updated", "cus_alice", "sub_alice", "paused");
    assert_eq!(send_event(&env, &paused).await, StatusCode::OK);
    assert_eq!(alice.org().await.1, "free");

    // The public endpoint reads at most 256 KB.
    let big = format!(r#"{{"id":"evt_big","type":"invoice.paid","pad":"{}"}}"#, "x".repeat(300 * 1024));
    assert_eq!(post_webhook(&env, &big, Some(sign(&big, now(), WEBHOOK_SECRET))).await, StatusCode::PAYLOAD_TOO_LARGE);
    env.teardown().await;
}
