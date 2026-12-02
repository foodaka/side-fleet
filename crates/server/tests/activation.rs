//! The activation funnel: each org's first machine, first task and first finished
//! task land in `org_milestones` once, show in the `org_activation` view, and send
//! the operator one Telegram message each (to a stand-in). Needs Postgres
//! (docker compose up -d).

use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::test_support::{base_database_url, FakeGithub, FakeTelegram, TestEnv, DEV_KEY, WORKER_TOKEN};
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

const DEFAULT_ORG: Uuid = Uuid::from_u128(1);

type Funnel = (Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// Someone signed in on the page, acting in their personal org.
struct Browser {
    base: String,
    cookie: String,
}

impl Browser {
    async fn call(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = Client::new().request(m, format!("{}{}", self.base, path)).header("cookie", format!("sf_session={}", self.cookie));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn org(&self) -> Uuid {
        let (_, me) = self.call(Method::GET, "/v1/me", None).await;
        me["orgs"][0]["id"].as_str().unwrap().parse().unwrap()
    }
    /// A machine token for the org: a worker that uses it registers there.
    async fn worker(&self, org: Uuid) -> Worker {
        let (s, t) = self.call(Method::POST, &format!("/v1/orgs/{org}/tokens"), Some(json!({"name": "laptop"}))).await;
        assert_eq!(s, StatusCode::CREATED, "{t}");
        Worker { base: self.base.clone(), token: t["token"].as_str().unwrap().to_string() }
    }
}

async fn create_run(base: &str, auth: impl FnOnce(reqwest::RequestBuilder) -> reqwest::RequestBuilder) -> (StatusCode, Value) {
    let r = auth(Client::new().post(format!("{base}/v1/runs")))
        .json(&json!({"task": "do it", "model": "claude-sonnet-5-5", "repo": "shop"}))
        .send()
        .await
        .unwrap();
    let s = r.status();
    (s, r.json().await.unwrap_or(Value::Null))
}

struct Worker {
    base: String,
    token: String,
}

impl Worker {
    async fn call(&self, m: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let r = Client::new().request(m, format!("{}{}", self.base, path)).bearer_auth(&self.token).json(&body).send().await.unwrap();
        let s = r.status();
        (s, r.json().await.unwrap_or(Value::Null))
    }
    async fn register(&self, id: &str) -> StatusCode {
        let caps = json!({"repos": [{"name": "shop", "path": "/tmp/shop", "id": ""}]});
        self.call(Method::POST, "/v1/worker/register", json!({"id": id, "display_name": id, "capabilities": caps, "active_runs": []})).await.0
    }
    /// Claim the next run on `id` and finish it with `status`.
    async fn run_one(&self, id: &str, status: &str) {
        let (s, run) = self.call(Method::POST, "/v1/worker/claim", json!({"worker_id": id, "repos": ["shop"], "busy_repos": []})).await;
        assert_eq!(s, StatusCode::OK, "{run}");
        let rid = run["id"].as_str().unwrap();
        let (s, done) = self.call(Method::POST, &format!("/v1/worker/runs/{rid}/finish?worker_id={id}"), json!({"status": status})).await;
        assert_eq!(s, StatusCode::OK, "{done}");
    }
}

async fn funnel(pool: &PgPool, org: Uuid) -> Option<Funnel> {
    sqlx::query_as("SELECT machine_connected_at, task_started_at, task_finished_at FROM org_activation WHERE org_id = $1")
        .bind(org)
        .fetch_optional(pool)
        .await
        .unwrap()
}

/// Milestones are recorded in the background: wait for `ok` to hold of the org's funnel.
async fn wait_for(pool: &PgPool, org: Uuid, ok: impl Fn(&Funnel) -> bool) -> Funnel {
    let mut f = funnel(pool, org).await.expect("the org is in org_activation");
    for _ in 0..100 {
        if ok(&f) {
            return f;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        f = funnel(pool, org).await.unwrap();
    }
    panic!("the funnel never got there: {f:?}");
}

/// Give background work that should do nothing a moment to do it anyway.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

#[tokio::test]
async fn each_milestone_is_recorded_once_and_sends_one_telegram_message() {
    let (tg, sent) = FakeTelegram::start().await;
    let gh = FakeGithub::start().await;
    let env = TestEnv::start_with(|c| {
        c.github = Some(gh);
        c.telegram = Some(tg);
    })
    .await;
    let alice = Browser { base: env.base_url.clone(), cookie: env.github_login("alice").await };
    let org = alice.org().await;
    assert_eq!(funnel(&env.pool, org).await, Some((None, None, None)), "signed up, nothing else yet");
    assert_eq!(funnel(&env.pool, DEFAULT_ORG).await, None, "the default org is not in the funnel");

    // The first machine counts; a second one leaves the time alone.
    let w = alice.worker(org).await;
    assert_eq!(w.register("one").await, StatusCode::OK);
    let (connected, _, _) = wait_for(&env.pool, org, |f| f.0.is_some()).await;
    assert_eq!(w.register("two").await, StatusCode::OK);
    assert_eq!(w.register("one").await, StatusCode::OK, "a restart registers again");
    settle().await;
    assert_eq!(funnel(&env.pool, org).await.unwrap().0, connected);

    // The first task counts as started; a failed one doesn't count as finished.
    let browser = |r: reqwest::RequestBuilder| r.header("cookie", format!("sf_session={}", alice.cookie));
    assert_eq!(create_run(&env.base_url, browser).await.0, StatusCode::ACCEPTED);
    wait_for(&env.pool, org, |f| f.1.is_some()).await;
    w.run_one("one", "failed").await;
    settle().await;
    assert_eq!(funnel(&env.pool, org).await.unwrap().2, None, "a failed task is not a finished one");

    // One that succeeds does.
    assert_eq!(create_run(&env.base_url, browser).await.0, StatusCode::ACCEPTED);
    w.run_one("one", "succeeded").await;
    let (_, started, finished) = wait_for(&env.pool, org, |f| f.2.is_some()).await;
    assert!(connected <= started && started <= finished, "{connected:?} {started:?} {finished:?}");

    // The default org (developer key, static worker token) never gets a row.
    let dev = |r: reqwest::RequestBuilder| r.bearer_auth(DEV_KEY);
    let ws = Worker { base: env.base_url.clone(), token: WORKER_TOKEN.into() };
    assert_eq!(ws.register("srv").await, StatusCode::OK);
    assert_eq!(create_run(&env.base_url, dev).await.0, StatusCode::ACCEPTED);
    ws.run_one("srv", "succeeded").await;
    settle().await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM org_milestones WHERE org_id = $1").bind(DEFAULT_ORG).fetch_one(&env.pool).await.unwrap();
    assert_eq!(n, 0);

    // One message for the sign-up and one per milestone, however often each was reached.
    for _ in 0..100 {
        if sent.lock().unwrap().len() >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    settle().await;
    let texts: Vec<String> = sent.lock().unwrap().iter().map(|(_, v)| v["text"].as_str().unwrap().to_string()).collect();
    assert_eq!(texts.len(), 4, "{texts:?}");
    assert!(texts[0].starts_with("Sidefleet: new sign-up"), "{texts:?}");
    assert_eq!(
        texts[1..],
        [
            "Sidefleet: alice connected its first machine (under a minute after signing up)",
            "Sidefleet: alice started its first task (under a minute after signing up)",
            "Sidefleet: alice finished its first task (under a minute after signing up)",
        ]
    );

    env.teardown().await;
}

#[tokio::test]
async fn a_milestone_that_cannot_be_stored_does_not_fail_the_request() {
    let env = TestEnv::start_hosted().await;
    let alice = Browser { base: env.base_url.clone(), cookie: env.github_login("alice").await };
    let org = alice.org().await;
    sqlx::query("DROP TABLE org_milestones CASCADE").execute(&env.pool).await.unwrap();

    let w = alice.worker(org).await;
    assert_eq!(w.register("one").await, StatusCode::OK);
    let browser = |r: reqwest::RequestBuilder| r.header("cookie", format!("sf_session={}", alice.cookie));
    assert_eq!(create_run(&env.base_url, browser).await.0, StatusCode::ACCEPTED);
    w.run_one("one", "succeeded").await;
    settle().await;

    env.teardown().await;
}

/// Migration 0043 fills the table from the machines and runs already there.
#[tokio::test]
async fn the_migration_backfills_milestones_from_existing_rows() {
    let base = base_database_url();
    let db = format!("sidefleet_test_{}", Uuid::new_v4().simple());
    let mut admin = PgConnection::connect(&base).await.expect("connect to Postgres");
    sqlx::query(&format!("CREATE DATABASE \"{db}\"")).execute(&mut admin).await.unwrap();
    let url = match base.rsplit_once('/') {
        Some((head, tail)) => format!("{head}/{db}{}", tail.find('?').map_or("", |i| &tail[i..])),
        None => panic!("odd database URL"),
    };
    let pool = PgPool::connect(&url).await.unwrap();

    // The database as it was before 0043: every other migration applied.
    let all = sqlx::migrate!("./migrations");
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = all.migrations.iter().filter(|m| m.version != 43).cloned().collect::<Vec<_>>().into();
    before.run(&pool).await.unwrap();

    let (busy, idle) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query(
        "INSERT INTO orgs (id, name, slug, created_at) VALUES
            ($1, 'Busy', 'busy', '2026-11-02 09:00Z'),
            ($2, 'Idle', 'idle', '2026-11-03 09:00Z')",
    )
    .bind(busy)
    .bind(idle)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workers (id, display_name, token_hash, org_id, created_at) VALUES
            ('old', 'old', 'x', $1, '2026-11-02 10:00Z'),
            ('new', 'new', 'x', $1, '2026-11-05 10:00Z'),
            ('srv', 'srv', 'x', $2, '2026-01-01 10:00Z')",
    )
    .bind(busy)
    .bind(DEFAULT_ORG)
    .execute(&pool)
    .await
    .unwrap();
    // busy: a restore first (not a task), a failed task, then one that succeeded.
    sqlx::query(
        "INSERT INTO runs (id, task, model, repo, status, org_id, kind, created_at, finished_at) VALUES
            (gen_random_uuid(), 'undo', 'm', 'shop', 'succeeded', $1, 'restore', '2026-11-02 10:30Z', '2026-11-02 10:31Z'),
            (gen_random_uuid(), 'a',    'm', 'shop', 'failed',    $1, 'agent',   '2026-11-02 11:00Z', '2026-11-02 11:05Z'),
            (gen_random_uuid(), 'b',    'm', 'shop', 'succeeded', $1, 'agent',   '2026-11-02 12:00Z', '2026-11-02 12:20Z'),
            (gen_random_uuid(), 'c',    'm', 'shop', 'succeeded', $2, 'agent',   '2026-01-01 11:00Z', '2026-01-01 11:05Z')",
    )
    .bind(busy)
    .bind(DEFAULT_ORG)
    .execute(&pool)
    .await
    .unwrap();

    all.run(&pool).await.unwrap();

    let at = |s: &str| Some(s.parse::<DateTime<Utc>>().unwrap());
    assert_eq!(
        funnel(&pool, busy).await,
        Some((at("2026-11-02T10:00:00Z"), at("2026-11-02T11:00:00Z"), at("2026-11-02T12:20:00Z")))
    );
    assert_eq!(funnel(&pool, idle).await, Some((None, None, None)));
    assert_eq!(funnel(&pool, DEFAULT_ORG).await, None);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM org_milestones WHERE org_id = $1").bind(DEFAULT_ORG).fetch_one(&pool).await.unwrap();
    assert_eq!(n, 0);
    let row: (String, String, DateTime<Utc>) = sqlx::query_as("SELECT slug, plan, signed_up_at FROM org_activation WHERE org_id = $1").bind(busy).fetch_one(&pool).await.unwrap();
    assert_eq!(row, ("busy".into(), "free".into(), "2026-11-02T09:00:00Z".parse().unwrap()));

    pool.close().await;
    let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS \"{db}\" WITH (FORCE)")).execute(&mut admin).await;
}
