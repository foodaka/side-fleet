//! Mainnet technical spike harness for Budgets v2 (PR 3).
//!
//! - Offline unit tests (default) verify challenge parsing, strict `Location` URL validation,
//!   5% fee rounding candidates, and secret redaction without touching the network.
//! - Live probes are marked `#[ignore]` and require explicit OpenRouter credentials; see
//!   `docs/TEMPO_SPIKE_NOTES.md` for the runbook and safety guardrails.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, Utc};
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use reqwest::Url;
use serde_json::{json, Value};
use uuid::Uuid;

const DEFAULT_OPENROUTER_BASE: &str = "https://openrouter.ai";
const DEFAULT_PURCHASE_URL: &str = "https://openrouter.ai/api/v1/credits/purchase";

/// Parsed `WWW-Authenticate: Payment ...` challenge parameters (lowercased keys).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PaymentChallenge {
    params: BTreeMap<String, String>,
}

/// Candidate 5% fee calculations in micro-USD (1 USD = 1_000_000 micros) for comparing
/// against OpenRouter's live `402` quote in Q3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FeeCandidates {
    credit_micros: i64,
    fee_floor_micros: i64,
    fee_half_up_micros: i64,
    fee_ceil_micros: i64,
}

impl FeeCandidates {
    fn total_floor(self) -> i64 {
        self.credit_micros + self.fee_floor_micros
    }

    fn total_half_up(self) -> i64 {
        self.credit_micros + self.fee_half_up_micros
    }

    fn total_ceil(self) -> i64 {
        self.credit_micros + self.fee_ceil_micros
    }
}

/// Compute 5% fee rounding candidates (5/100 = 1/20) for a non-negative credit amount in micro-USD.
fn compute_five_percent_fee_micros(credit_micros: i64) -> Option<FeeCandidates> {
    if credit_micros < 0 {
        return None;
    }
    let c = i128::from(credit_micros);
    let fee_floor = (c / 20) as i64;
    let fee_half_up = ((c + 10) / 20) as i64;
    let fee_ceil = ((c + 19) / 20) as i64;
    Some(FeeCandidates {
        credit_micros,
        fee_floor_micros: fee_floor,
        fee_half_up_micros: fee_half_up,
        fee_ceil_micros: fee_ceil,
    })
}

/// Parse all `Payment` auth challenges from one or more `WWW-Authenticate` header values.
///
/// Supports RFC 9110 auth-param lists (`key="quoted \"val\"", key2=token`), case-insensitive
/// `Payment` scheme matching, and multiple challenges in a single header or across headers.
fn parse_www_authenticate_payment<'a>(
    headers: impl IntoIterator<Item = &'a str>,
) -> Vec<PaymentChallenge> {
    let mut out = Vec::new();
    for raw in headers {
        let mut rest = raw.trim();
        while !rest.is_empty() {
            // Find the start of a "Payment " scheme (case-insensitive) at a token boundary.
            let Some(after_scheme) = strip_scheme_prefix(rest, "payment") else {
                // Skip past the next unquoted comma to look for another challenge in the same header.
                if let Some(next) = skip_to_next_comma(rest) {
                    rest = next.trim_start();
                    continue;
                }
                break;
            };

            let (params, remainder) = parse_auth_params(after_scheme);
            if !params.is_empty() {
                out.push(PaymentChallenge { params });
            }
            rest = remainder.trim_start();
        }
    }
    out
}

fn strip_scheme_prefix<'a>(s: &'a str, scheme: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let n = scheme.len();
    if bytes.len() <= n {
        return None;
    }
    if !s.is_char_boundary(n) {
        return None;
    }
    if !s[..n].eq_ignore_ascii_case(scheme) {
        return None;
    }
    let next = bytes[n];
    if !next.is_ascii_whitespace() {
        return None;
    }
    Some(s[n..].trim_start())
}

fn skip_to_next_comma(s: &str) -> Option<&str> {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == ',' {
            return Some(&s[idx + 1..]);
        }
    }
    None
}

fn parse_auth_params(input: &str) -> (BTreeMap<String, String>, &str) {
    let mut params = BTreeMap::new();
    let mut rest = input.trim_start();

    while !rest.is_empty() {
        // Peek ahead: if we hit another auth scheme (token followed by whitespace then token=...),
        // stop parsing this challenge and return the remainder.
        let key_end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.')
            .unwrap_or(rest.len());
        if key_end == 0 {
            break;
        }
        let key = &rest[..key_end];
        let after_key = rest[key_end..].trim_start();
        let Some(after_eq) = after_key.strip_prefix('=') else {
            // Not a key=value pair — likely the start of a new auth scheme.
            return (params, rest);
        };
        let val_start = after_eq.trim_start();
        let (val, after_val) = if let Some(quoted) = val_start.strip_prefix('"') {
            let mut buf = String::new();
            let mut escaped = false;
            let mut end_idx = None;
            for (idx, ch) in quoted.char_indices() {
                if escaped {
                    buf.push(ch);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    end_idx = Some(idx);
                    break;
                } else {
                    buf.push(ch);
                }
            }
            let Some(close) = end_idx else {
                // Unterminated quoted string — abort parsing this malformed challenge.
                return (BTreeMap::new(), "");
            };
            (buf, &quoted[close + 1..])
        } else {
            let end = val_start
                .find(|c: char| c == ',' || c.is_ascii_whitespace())
                .unwrap_or(val_start.len());
            (val_start[..end].to_string(), &val_start[end..])
        };

        params.insert(key.to_ascii_lowercase(), val);

        let trimmed = after_val.trim_start();
        if let Some(after_comma) = trimmed.strip_prefix(',') {
            rest = after_comma.trim_start();
        } else {
            rest = trimmed;
            break;
        }
    }

    (params, rest)
}

/// Strictly validate an OpenRouter `202` `Location` header or configured OpenRouter API URL.
///
/// Only accepts:
/// - Relative `/api/...` paths (normalized against `https://openrouter.ai`), OR
/// - Absolute `https://openrouter.ai/api/...` URLs with no port override, no userinfo,
///   no backslashes, no control characters, and no `..` path traversal segments.
fn validate_openrouter_location_url(raw: &str) -> Result<Url, String> {
    if raw.is_empty() {
        return Err("Location URL is empty".into());
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Location URL contains control or whitespace characters".into());
    }
    if raw.contains('\\') {
        return Err("Location URL must not contain backslashes".into());
    }

    let url = if raw.starts_with('/') {
        if raw.starts_with("//") {
            return Err("protocol-relative Location URL is rejected".into());
        }
        if !raw.starts_with("/api/") {
            return Err(format!("relative Location path must start with /api/: {raw}"));
        }
        // Check raw segments before URL normalization collapses `..`.
        if raw.split('?').next().unwrap_or("").split('/').any(|seg| seg == ".." || seg == ".") {
            return Err("Location URL must not contain dot path segments".into());
        }
        Url::parse(&format!("{DEFAULT_OPENROUTER_BASE}{raw}"))
            .map_err(|e| format!("invalid relative Location URL: {e}"))?
    } else {
        let parsed = Url::parse(raw).map_err(|e| format!("invalid Location URL: {e}"))?;
        if parsed.scheme() != "https" {
            return Err(format!("Location URL must use https, got {}", parsed.scheme()));
        }
        if parsed.host_str() != Some("openrouter.ai") {
            return Err(format!("Location URL host must be openrouter.ai, got {:?}", parsed.host_str()));
        }
        if parsed.port().is_some() {
            return Err("Location URL must not specify a non-default port".into());
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("Location URL must not include userinfo".into());
        }
        // Check raw path before normalization for `..` or `.` segments.
        let after_host = raw
            .strip_prefix("https://openrouter.ai")
            .ok_or_else(|| "Location URL must start with exact https://openrouter.ai".to_string())?;
        let raw_path = after_host.split(['?', '#']).next().unwrap_or("");
        if !raw_path.starts_with("/api/") {
            return Err(format!("Location URL path must start with /api/, got {raw_path}"));
        }
        if raw_path.split('/').any(|seg| seg == ".." || seg == ".") {
            return Err("Location URL must not contain dot path segments".into());
        }
        parsed
    };

    if url.fragment().is_some() {
        return Err("Location URL must not contain a fragment".into());
    }
    Ok(url)
}

/// Redact an OpenRouter secret key for safe spike logging.
fn redact_key_preview(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.len() <= 12 {
        return "[REDACTED]".to_string();
    }
    let prefix: String = trimmed.chars().take(6).collect();
    let suffix: String = trimmed.chars().rev().take(4).collect::<String>().chars().rev().collect();
    format!("{prefix}...{suffix} (len={})", trimmed.len())
}

fn load_mgmt_key() -> Result<String, String> {
    if let Ok(path) = std::env::var("OPENROUTER_MGMT_KEY_FILE") {
        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("failed to read OPENROUTER_MGMT_KEY_FILE ({path}): {e}"))?;
        let trimmed = content.trim().to_string();
        if trimmed.is_empty() {
            return Err(format!("OPENROUTER_MGMT_KEY_FILE ({path}) is empty"));
        }
        return Ok(trimmed);
    }
    if let Ok(key) = std::env::var("OPENROUTER_MGMT_KEY") {
        let trimmed = key.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    Err("set OPENROUTER_MGMT_KEY_FILE or OPENROUTER_MGMT_KEY to run live OpenRouter spike probes".into())
}

fn hardened_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .expect("build hardened spike reqwest client")
}

fn header_strs<'a>(values: impl Iterator<Item = &'a HeaderValue>) -> Vec<&'a str> {
    values.filter_map(|v| v.to_str().ok()).collect()
}

// ---------------------------------------------------------------------------
// Offline unit tests (run in standard CI: `cargo test --workspace --locked`)
// ---------------------------------------------------------------------------

#[test]
fn parses_www_authenticate_payment_challenges() {
    let h1 = r#"Payment id="ch_123", realm="openrouter.ai", method="tempo", intent="charge", request="eyJ0b2tlbiI6IlVTREMuZSIsImFtb3VudCI6IjUyNTAwMDAifQ""#;
    let parsed = parse_www_authenticate_payment([h1]);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].params.get("id").map(String::as_str), Some("ch_123"));
    assert_eq!(parsed[0].params.get("realm").map(String::as_str), Some("openrouter.ai"));
    assert_eq!(parsed[0].params.get("method").map(String::as_str), Some("tempo"));
    assert_eq!(parsed[0].params.get("intent").map(String::as_str), Some("charge"));
    assert!(parsed[0].params.contains_key("request"));

    // Case-insensitive scheme + preceding non-Payment scheme + escaped quotes + unquoted token
    let h2 = r#"Bearer realm="api", payment ID="ch_456", note="hello, \"world\"", expires=1735000000"#;
    let parsed2 = parse_www_authenticate_payment([h2]);
    assert_eq!(parsed2.len(), 1);
    assert_eq!(parsed2[0].params.get("id").map(String::as_str), Some("ch_456"));
    assert_eq!(parsed2[0].params.get("note").map(String::as_str), Some(r#"hello, "world""#));
    assert_eq!(parsed2[0].params.get("expires").map(String::as_str), Some("1735000000"));

    // Two Payment challenges in a single WWW-Authenticate header
    let h3 = r#"Payment id="ch_a", method="tempo", Payment id="ch_b", method="stripe""#;
    let parsed3 = parse_www_authenticate_payment([h3]);
    assert_eq!(parsed3.len(), 2);
    assert_eq!(parsed3[0].params.get("id").map(String::as_str), Some("ch_a"));
    assert_eq!(parsed3[1].params.get("id").map(String::as_str), Some("ch_b"));

    // Unrelated or malformed headers return empty
    assert!(parse_www_authenticate_payment([r#"Basic realm="foo""#]).is_empty());
    assert!(parse_www_authenticate_payment([r#"Payment id="unterminated"#]).is_empty());
}

#[test]
fn validates_openrouter_location_urls_strictly() {
    // Valid absolute and relative OpenRouter API paths
    let ok_abs = validate_openrouter_location_url("https://openrouter.ai/api/v1/credits/purchase/abc-123")
        .expect("valid absolute URL");
    assert_eq!(ok_abs.as_str(), "https://openrouter.ai/api/v1/credits/purchase/abc-123");

    let ok_rel = validate_openrouter_location_url("/api/v1/credits/purchase/abc-123?poll=1")
        .expect("valid relative URL");
    assert_eq!(ok_rel.as_str(), "https://openrouter.ai/api/v1/credits/purchase/abc-123?poll=1");

    // Rejected URLs: wrong scheme, foreign host, protocol-relative, traversal, port, userinfo, fragment, non-/api/
    for bad in [
        "",
        "http://openrouter.ai/api/v1/credits/purchase/1",
        "https://evil.example/api/v1/credits/purchase/1",
        "https://openrouter.ai.evil.com/api/v1/credits/purchase/1",
        "//evil.example/api/v1/credits/purchase/1",
        "https://openrouter.ai:8443/api/v1/credits/purchase/1",
        "https://user:pass@openrouter.ai/api/v1/credits/purchase/1",
        "https://openrouter.ai/api/v1/../admin",
        "/api/v1/../admin",
        "/other/path",
        "https://openrouter.ai/login",
        "https://openrouter.ai/api/v1/credits/purchase/1#frag",
        r"https://openrouter.ai/api/v1/credits\purchase",
        "https://openrouter.ai/api/v1/credits/1\nX-Injected: 1",
    ] {
        assert!(
            validate_openrouter_location_url(bad).is_err(),
            "expected Location URL to be rejected: {bad:?}"
        );
    }
}

#[test]
fn computes_five_percent_fee_rounding_candidates() {
    // $5.00 = 5_000_000 micros -> 5% = 250_000 micros (exact)
    let five = compute_five_percent_fee_micros(5_000_000).unwrap();
    assert_eq!(five.fee_floor_micros, 250_000);
    assert_eq!(five.fee_half_up_micros, 250_000);
    assert_eq!(five.fee_ceil_micros, 250_000);
    assert_eq!(five.total_half_up(), 5_250_000);

    // Non-divisible micro amount: 101 micros -> 5% = 5.05 micros
    let frac = compute_five_percent_fee_micros(101).unwrap();
    assert_eq!(frac.fee_floor_micros, 5);
    assert_eq!(frac.fee_half_up_micros, 5);
    assert_eq!(frac.fee_ceil_micros, 6);
    assert_eq!(frac.total_floor(), 106);
    assert_eq!(frac.total_ceil(), 107);

    // Halfway case: 110 micros -> 5% = 5.5 micros
    let half = compute_five_percent_fee_micros(110).unwrap();
    assert_eq!(half.fee_floor_micros, 5);
    assert_eq!(half.fee_half_up_micros, 6);
    assert_eq!(half.fee_ceil_micros, 6);

    assert!(compute_five_percent_fee_micros(-1).is_none());
}

#[test]
fn redacts_key_preview_safely() {
    assert_eq!(redact_key_preview("short"), "[REDACTED]");
    let preview = redact_key_preview("sk-or-v1-abcdefghijklmnopqrstuvwxyz1234");
    assert_eq!(preview, "sk-or-...1234 (len=39)");
    assert!(!preview.contains("abcdefgh"));
}

// ---------------------------------------------------------------------------
// Live mainnet probes (ignored by default; run manually with real credentials)
// ---------------------------------------------------------------------------

/// Q1: Verify whether a single Custom OpenRouter management key supports both
/// `/api/v1/keys` provisioning and `billing:write` (402 challenge vs 403 forbidden).
#[tokio::test]
#[ignore = "live OpenRouter probe; set OPENROUTER_MGMT_KEY_FILE or OPENROUTER_MGMT_KEY"]
async fn spike_q1_openrouter_key_permissions() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let purchase_url = std::env::var("TEMPO_SPIKE_PURCHASE_URL")
        .unwrap_or_else(|_| DEFAULT_PURCHASE_URL.to_string());
    let purchase_url = validate_openrouter_location_url(&purchase_url)
        .expect("TEMPO_SPIKE_PURCHASE_URL must be a valid https://openrouter.ai/api/... URL");

    println!("[Q1] Using management key: {}", redact_key_preview(&mgmt_key));
    let client = hardened_http_client();

    let credits_resp = client
        .get(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/credits"))
        .bearer_auth(&mgmt_key)
        .send()
        .await
        .expect("GET /api/v1/credits");
    let credits_status = credits_resp.status();
    let credits_body = credits_resp.text().await.unwrap_or_default();
    println!("[Q1] GET /api/v1/credits -> {credits_status} body={credits_body}");

    let keys_resp = client
        .get(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys"))
        .bearer_auth(&mgmt_key)
        .send()
        .await
        .expect("GET /api/v1/keys");
    let keys_status = keys_resp.status();
    let keys_body = keys_resp.text().await.unwrap_or_default();
    let keys_count = serde_json::from_str::<Value>(&keys_body)
        .ok()
        .and_then(|v| v.get("data")?.as_array().map(|a| a.len()));
    println!("[Q1] GET /api/v1/keys -> {keys_status} count={keys_count:?}");

    // Unpaid purchase probe (no Authorization: Payment header -> spends $0.00).
    let probe_resp = client
        .post(purchase_url)
        .header("X-Api-Key", &mgmt_key)
        .json(&json!({ "amount": 5 }))
        .send()
        .await
        .expect("POST purchase probe");
    let probe_status = probe_resp.status();
    let www_auth: Vec<String> = header_strs(probe_resp.headers().get_all("www-authenticate").iter())
        .into_iter()
        .map(String::from)
        .collect();
    let probe_body = probe_resp.text().await.unwrap_or_default();
    println!("[Q1] Unpaid purchase probe -> {probe_status}");
    println!("[Q1] WWW-Authenticate headers ({}): {www_auth:?}", www_auth.len());
    println!("[Q1] Body: {probe_body}");

    assert!(credits_status.is_success(), "expected GET /api/v1/credits to succeed, got {credits_status}");
    assert!(keys_status.is_success(), "expected GET /api/v1/keys to succeed, got {keys_status}");
}

/// Q2: Verify `POST /api/v1/keys` `expires_at` support, `GET /api/v1/keys/{hash}` usage,
/// and optional streaming overshoot when `TEMPO_SPIKE_TEST_MODEL` is set. Always revokes the key.
#[tokio::test]
#[ignore = "live OpenRouter probe; creates and immediately revokes a $0.05 scoped test key"]
async fn spike_q2_key_limits_and_expiry() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let client = hardened_http_client();
    let expires_at = (Utc::now() + ChronoDuration::minutes(5)).to_rfc3339();
    let key_name = format!("sidefleet-spike-q2-{}", Uuid::new_v4().simple());

    println!("[Q2] Minting $0.05 test key {key_name} with expires_at={expires_at}");
    let create_resp = client
        .post(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys"))
        .bearer_auth(&mgmt_key)
        .json(&json!({
            "name": key_name,
            "limit": 0.05,
            "expires_at": expires_at,
        }))
        .send()
        .await
        .expect("POST /api/v1/keys");
    let create_status = create_resp.status();
    let create_body: Value = create_resp.json().await.unwrap_or(Value::Null);
    println!("[Q2] POST /api/v1/keys -> {create_status}");

    let scoped_key = create_body.get("key").and_then(Value::as_str).map(String::from);
    let key_hash = create_body
        .get("data")
        .and_then(|d| d.get("hash"))
        .and_then(Value::as_str)
        .map(String::from);
    println!(
        "[Q2] data.expires_at={:?} data.limit={:?} hash={:?}",
        create_body.pointer("/data/expires_at"),
        create_body.pointer("/data/limit"),
        key_hash,
    );

    // Run optional inference test inside a block so we ALWAYS revoke the key afterward.
    let mut test_err: Option<String> = None;
    if !create_status.is_success() {
        test_err = Some(format!("POST /api/v1/keys returned {create_status}: {create_body}"));
    } else if let (Some(sk), Some(hash)) = (scoped_key.as_deref(), key_hash.as_deref()) {
        if let Ok(model) = std::env::var("TEMPO_SPIKE_TEST_MODEL") {
            println!("[Q2] Running optional completion with model={model} using {}", redact_key_preview(sk));
            let chat_resp = client
                .post(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/chat/completions"))
                .bearer_auth(sk)
                .json(&json!({
                    "model": model,
                    "max_tokens": 64,
                    "messages": [{ "role": "user", "content": "Reply with the word ok." }]
                }))
                .send()
                .await;
            match chat_resp {
                Ok(r) => {
                    let st = r.status();
                    let body = r.text().await.unwrap_or_default();
                    println!("[Q2] chat/completions -> {st} (body len={})", body.len());
                }
                Err(e) => println!("[Q2] chat/completions error: {e}"),
            }
        }

        let usage_resp = client
            .get(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys/{hash}"))
            .bearer_auth(&mgmt_key)
            .send()
            .await;
        if let Ok(r) = usage_resp {
            let st = r.status();
            let body = r.text().await.unwrap_or_default();
            println!("[Q2] GET /api/v1/keys/{hash} -> {st} body={body}");
        }
    }

    if let Some(hash) = key_hash.as_deref() {
        let del = client
            .delete(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys/{hash}"))
            .bearer_auth(&mgmt_key)
            .send()
            .await;
        println!("[Q2] Cleanup DELETE /api/v1/keys/{hash} -> {:?}", del.map(|r| r.status()));
    }

    if let Some(err) = test_err {
        panic!("{err}");
    }
}

/// Q3 (non-spending half): Capture and parse the exact `402 Payment Required` challenge
/// returned by OpenRouter for a `$5.00` (or `TEMPO_SPIKE_AMOUNT_USD`) purchase quote.
#[tokio::test]
#[ignore = "live OpenRouter 402 quote probe (spends $0.00); set OPENROUTER_MGMT_KEY_FILE or OPENROUTER_MGMT_KEY"]
async fn spike_q3_openrouter_402_challenge_probe() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let amount_usd: i64 = std::env::var("TEMPO_SPIKE_AMOUNT_USD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let purchase_url = std::env::var("TEMPO_SPIKE_PURCHASE_URL")
        .unwrap_or_else(|_| DEFAULT_PURCHASE_URL.to_string());
    let purchase_url = validate_openrouter_location_url(&purchase_url)
        .expect("TEMPO_SPIKE_PURCHASE_URL must be a valid https://openrouter.ai/api/... URL");

    let candidates = compute_five_percent_fee_micros(amount_usd * 1_000_000)
        .expect("positive TEMPO_SPIKE_AMOUNT_USD");
    println!(
        "[Q3] Probing {purchase_url} for ${amount_usd} (expected 5% total micros: floor={} half_up={} ceil={})",
        candidates.total_floor(),
        candidates.total_half_up(),
        candidates.total_ceil(),
    );

    let client = hardened_http_client();
    let resp = client
        .post(purchase_url)
        .header("X-Api-Key", &mgmt_key)
        .json(&json!({ "amount": amount_usd }))
        .send()
        .await
        .expect("POST 402 quote probe");

    let status = resp.status();
    let raw_headers: Vec<String> = header_strs(resp.headers().get_all("www-authenticate").iter())
        .into_iter()
        .map(String::from)
        .collect();
    let parsed = parse_www_authenticate_payment(raw_headers.iter().map(String::as_str));
    let body = resp.text().await.unwrap_or_default();

    println!("[Q3] HTTP status: {status}");
    println!("[Q3] Raw WWW-Authenticate ({}): {raw_headers:?}", raw_headers.len());
    println!("[Q3] Parsed Payment challenges ({}): {parsed:#?}", parsed.len());
    println!("[Q3] Response body: {body}");

    assert_eq!(status.as_u16(), 402, "expected 402 Payment Required from unpaid purchase probe");
    assert!(
        !parsed.is_empty(),
        "expected at least one WWW-Authenticate: Payment challenge header"
    );
}

/// Q3/Q6 settlement poll probe: Given a live `202` `Location` URL in `TEMPO_SPIKE_STATUS_URL`,
/// poll every 5s (up to 5m) and record state transitions and real settlement latency.
#[tokio::test]
#[ignore = "live settlement poll probe; set TEMPO_SPIKE_STATUS_URL and OPENROUTER_MGMT_KEY_FILE"]
async fn spike_q3_q6_settlement_poll_probe() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let raw_url = std::env::var("TEMPO_SPIKE_STATUS_URL")
        .expect("set TEMPO_SPIKE_STATUS_URL to the 202 Location URL to poll");
    let status_url = validate_openrouter_location_url(&raw_url)
        .expect("TEMPO_SPIKE_STATUS_URL failed strict OpenRouter Location validation");

    let client = hardened_http_client();
    let started = Instant::now();
    let deadline = Duration::from_secs(300);

    println!("[Q3-poll] Polling {status_url} every 5s (max 300s)...");
    while started.elapsed() < deadline {
        let resp = client
            .get(status_url.clone())
            .header("X-Api-Key", &mgmt_key)
            .send()
            .await
            .expect("GET settlement status");
        let st = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let elapsed_s = started.elapsed().as_secs_f64();
        println!("[Q3-poll +{elapsed_s:.1}s] HTTP {st} body={body}");

        if let Ok(v) = serde_json::from_str::<Value>(&body) {
            let state = v
                .get("status")
                .or_else(|| v.pointer("/data/status"))
                .and_then(Value::as_str);
            if matches!(state, Some("credited" | "completed" | "failed" | "expired")) {
                println!("[Q3-poll] Reached terminal state {state:?} in {elapsed_s:.1}s");
                return;
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    panic!("settlement poll did not reach a terminal state within 300s");
}
