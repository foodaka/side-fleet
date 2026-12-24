//! `/v1/runs` is polled by every open page, so an unchanged list answers `304` with no body.

use reqwest::{header, Client, Response, StatusCode};
use serde_json::{json, Value};
use sidefleet_server::test_support::{TestEnv, DEV_KEY};

async fn create(http: &Client, base: &str) {
    let r = http
        .post(format!("{base}/v1/runs"))
        .bearer_auth(DEV_KEY)
        .json(&json!({"task": "Fix the flaky test", "agent": "claude", "model": "sonnet", "repo": "acme/app"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::ACCEPTED);
}

async fn list(http: &Client, base: &str, etag: Option<&str>) -> Response {
    let mut r = http.get(format!("{base}/v1/runs?limit=100")).bearer_auth(DEV_KEY);
    if let Some(etag) = etag {
        r = r.header(header::IF_NONE_MATCH, etag);
    }
    r.send().await.unwrap()
}

fn etag(r: &Response) -> String {
    r.headers()[header::ETAG].to_str().unwrap().to_owned()
}

#[tokio::test]
async fn an_unchanged_run_list_is_not_sent_again() {
    let env = TestEnv::start().await;
    let http = Client::new();
    create(&http, &env.base_url).await;

    let first = list(&http, &env.base_url, None).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(first.headers()[header::CACHE_CONTROL], "private, no-cache");
    // Another user's or org's answer must never be reused.
    let vary = first.headers().get_all(header::VARY).iter().map(|v| v.to_str().unwrap().to_lowercase()).collect::<Vec<_>>().join(", ");
    for name in ["authorization", "cookie", "x-sidefleet-org"] {
        assert!(vary.contains(name), "Vary misses {name}: {vary}");
    }
    let tag = etag(&first);
    assert_eq!(first.json::<Vec<Value>>().await.unwrap().len(), 1);

    let again = list(&http, &env.base_url, Some(&tag)).await;
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(etag(&again), tag);
    assert!(again.bytes().await.unwrap().is_empty());

    // A proxy may send several, or drop the weak marker.
    let among = format!("\"other\", {}", tag.trim_start_matches("W/"));
    assert_eq!(list(&http, &env.base_url, Some(&among)).await.status(), StatusCode::NOT_MODIFIED);

    create(&http, &env.base_url).await;
    let changed = list(&http, &env.base_url, Some(&tag)).await;
    assert_eq!(changed.status(), StatusCode::OK);
    assert_ne!(etag(&changed), tag);
    assert_eq!(changed.json::<Vec<Value>>().await.unwrap().len(), 2);
}
