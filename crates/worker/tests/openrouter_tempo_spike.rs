//! Mainnet technical spike harness for Budgets v2 (PR 3).
//!
//! - Offline unit tests (default) verify challenge parsing, strict Location URL validation,
//!   5% fee rounding candidates, and secret redaction without touching the network.
//! - Live probes are marked #[ignore] and require explicit OpenRouter credentials; see
//!   docs/TEMPO_SPIKE_NOTES.md for the runbook and safety guardrails.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use reqwest::Url;
use serde_json::{json, Value};
use uuid::Uuid;

const DEFAULT_OPENROUTER_BASE: &str = "https://openrouter.ai";
const DEFAULT_PURCHASE_URL: &str = "https://openrouter.ai/api/v1/credits/purchases";
const DEFAULT_POLL_INTERVAL_SECS: u64 = 10;
const DEFAULT_POLL_TIMEOUT_SECS: u64 = 1800; // 30 minutes per OpenRouter guidance

/// Parsed WWW-Authenticate: Payment challenge parameters (lowercased keys).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PaymentChallenge {
    params: BTreeMap<String, String>,
}

/// Candidate 5% fee calculations in micro-USD (1 USD = 1_000_000 micros) for comparing
/// against OpenRouter's live 402 quote in Q3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FeeCandidates {
    credit_micros: i64,
    fee_floor_micros: i64,
    fee_half_up_micros: i64,
    fee_ceil_micros: i64,
}

impl FeeCandidates {
    fn total_floor(self) -> Option<i64> {
        self.credit_micros.checked_add(self.fee_floor_micros)
    }

    fn total_half_up(self) -> Option<i64> {
        self.credit_micros.checked_add(self.fee_half_up_micros)
    }

    fn total_ceil(self) -> Option<i64> {
        self.credit_micros.checked_add(self.fee_ceil_micros)
    }
}

/// Compute 5% fee rounding candidates (5/100 = 1/20) for a strictly positive credit amount in micro-USD.
fn compute_five_percent_fee_micros(credit_micros: i64) -> Option<FeeCandidates> {
    if credit_micros <= 0 {
        return None;
    }
    let c = i128::from(credit_micros);
    let fee_floor = i64::try_from(c / 20).ok()?;
    let fee_half_up = i64::try_from((c + 10) / 20).ok()?;
    let fee_ceil = i64::try_from((c + 19) / 20).ok()?;
    credit_micros.checked_add(fee_ceil)?;
    Some(FeeCandidates {
        credit_micros,
        fee_floor_micros: fee_floor,
        fee_half_up_micros: fee_half_up,
        fee_ceil_micros: fee_ceil,
    })
}

/// Parse a positive integer USD amount from an environment string and return (usd, micros).
fn parse_positive_usd_amount(raw: &str) -> Result<(i64, i64), String> {
    let trimmed = raw.trim();
    let usd: i64 = trimmed
        .parse()
        .map_err(|_| format!("invalid positive integer USD amount: {trimmed:?}"))?;
    if usd <= 0 {
        return Err(format!("USD amount must be positive, got {usd}"));
    }
    let micros = usd
        .checked_mul(1_000_000)
        .ok_or_else(|| format!("USD amount overflows micro-USD: {usd}"))?;
    Ok((usd, micros))
}

/// Parse all Payment auth challenges from one or more WWW-Authenticate header values.
///
/// Supports RFC 9110 auth-param lists (key="quoted \"val\"", key2=token), case-insensitive
/// Payment scheme matching, and multiple challenges in a single header or across headers.
/// Rejects any challenge containing duplicate parameter keys or unterminated quoted strings.
fn parse_www_authenticate_payment<'a>(
    headers: impl IntoIterator<Item = &'a str>,
) -> Vec<PaymentChallenge> {
    let mut out = Vec::new();
    for raw in headers {
        let mut rest = raw.trim();
        while !rest.is_empty() {
            let Some(after_scheme) = strip_scheme_prefix(rest, "payment") else {
                if let Some(next) = skip_to_next_comma(rest) {
                    rest = next.trim_start();
                    continue;
                }
                break;
            };

            let (params, remainder) = parse_auth_params(after_scheme);
            if let Some(params) = params {
                if !params.is_empty() {
                    out.push(PaymentChallenge { params });
                }
            }
            rest = remainder.trim_start();
        }
    }
    out
}

fn strip_scheme_prefix<'a>(s: &'a str, scheme: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let n = scheme.len();
    if bytes.len() <= n || !s.is_char_boundary(n) {
        return None;
    }
    if !s[..n].eq_ignore_ascii_case(scheme) {
        return None;
    }
    if !bytes[n].is_ascii_whitespace() {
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

fn parse_auth_params(input: &str) -> (Option<BTreeMap<String, String>>, &str) {
    let mut params = BTreeMap::new();
    let mut duplicate = false;
    let mut rest = input.trim_start();

    while !rest.is_empty() {
        let key_end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.')
            .unwrap_or(rest.len());
        if key_end == 0 {
            break;
        }
        let key = &rest[..key_end];
        let after_key = rest[key_end..].trim_start();
        let Some(after_eq) = after_key.strip_prefix('=') else {
            // Not a key=value pair — likely the start of another auth scheme.
            return (if duplicate { None } else { Some(params) }, rest);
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
                return (None, "");
            };
            (buf, &quoted[close + 1..])
        } else {
            let end = val_start
                .find(|c: char| c == ',' || c.is_ascii_whitespace())
                .unwrap_or(val_start.len());
            (val_start[..end].to_string(), &val_start[end..])
        };

        let lower_key = key.to_ascii_lowercase();
        if params.insert(lower_key, val).is_some() {
            duplicate = true;
        }

        let trimmed = after_val.trim_start();
        if let Some(after_comma) = trimmed.strip_prefix(',') {
            rest = after_comma.trim_start();
        } else {
            rest = trimmed;
            break;
        }
    }

    (if duplicate { None } else { Some(params) }, rest)
}

fn is_dot_or_encoded_dot_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "." | ".." | "%2e" | "%2e%2e" | ".%2e" | "%2e."
    )
}

/// Strictly validate an OpenRouter 202 Location header or configured OpenRouter API URL.
///
/// Only accepts:
/// - Relative /api/... paths (normalized against https://openrouter.ai), OR
/// - Absolute https://openrouter.ai/api/... URLs with no port override, no userinfo,
///   no backslashes, no control characters, no fragments, and no raw or percent-encoded dot
///   traversal segments.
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
        let raw_path = raw.split(['?', '#']).next().unwrap_or("");
        if !raw_path.starts_with("/api/") {
            return Err(format!("relative Location path must start with /api/: {raw}"));
        }
        if raw_path.split('/').any(is_dot_or_encoded_dot_segment) {
            return Err("Location URL must not contain dot or percent-encoded dot segments".into());
        }
        Url::parse(&format!("{DEFAULT_OPENROUTER_BASE}{raw}"))
            .map_err(|e| format!("invalid relative Location URL: {e}"))?
    } else {
        let after_host = raw
            .strip_prefix("https://openrouter.ai")
            .ok_or_else(|| "Location URL must start with exact https://openrouter.ai".to_string())?;
        let raw_path = after_host.split(['?', '#']).next().unwrap_or("");
        if !raw_path.starts_with("/api/") {
            return Err(format!("Location URL path must start with /api/, got {raw_path}"));
        }
        if raw_path.split('/').any(is_dot_or_encoded_dot_segment) {
            return Err("Location URL must not contain dot or percent-encoded dot segments".into());
        }
        Url::parse(raw).map_err(|e| format!("invalid Location URL: {e}"))?
    };

    // Re-validate all invariants on the parsed & normalized URL for both branches.
    if url.scheme() != "https" {
        return Err(format!("Location URL must use https, got {}", url.scheme()));
    }
    if url.host_str() != Some("openrouter.ai") {
        return Err(format!("Location URL host must be openrouter.ai, got {:?}", url.host_str()));
    }
    if url.port().is_some() {
        return Err("Location URL must not specify a non-default port".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Location URL must not include userinfo".into());
    }
    if !url.path().starts_with("/api/") {
        return Err(format!("parsed Location URL path must start with /api/, got {}", url.path()));
    }
    if url.fragment().is_some() {
        return Err("Location URL must not contain a fragment".into());
    }
    Ok(url)
}

/// Redact an OpenRouter secret key for safe spike logging.
/// Uses character count (never byte length) so short ASCII or multi-byte secrets never leak.
fn redact_key_preview(secret: &str) -> String {
    let trimmed = secret.trim();
    let char_count = trimmed.chars().count();
    if char_count <= 20 {
        return "[REDACTED]".to_string();
    }
    let prefix: String = trimmed.chars().take(6).collect();
    let suffix: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("{prefix}...{suffix} (chars={char_count})")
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

/// Paginated lookup of a key's hash by its exact name (cleanup fallback if create response lost hash).
async fn find_key_hash_by_name(
    client: &reqwest::Client,
    mgmt_key: &str,
    name: &str,
) -> Option<String> {
    for page in 0..10 {
        let offset = page * 100;
        let resp = client
            .get(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys?offset={offset}&limit=100"))
            .bearer_auth(mgmt_key)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        let arr = body.get("data").and_then(Value::as_array)?;
        for item in arr {
            if item.get("name").and_then(Value::as_str) == Some(name) {
                if let Some(h) = item.get("hash").and_then(Value::as_str) {
                    return Some(h.to_string());
                }
            }
        }
        if arr.len() < 100 {
            break;
        }
    }
    None
}

/// Retry DELETE /api/v1/keys/{hash} up to 3 times; accept only 2xx or 404.
async fn revoke_key_with_retries(
    client: &reqwest::Client,
    mgmt_key: &str,
    hash: &str,
) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 1..=3 {
        match client
            .delete(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys/{hash}"))
            .bearer_auth(mgmt_key)
            .send()
            .await
        {
            Ok(resp) => {
                let st = resp.status();
                if st.is_success() || st.as_u16() == 404 {
                    println!("[Q2] Cleanup DELETE /api/v1/keys/{hash} -> {st} (attempt {attempt})");
                    return Ok(());
                }
                let body = resp.text().await.unwrap_or_default();
                last_err = format!("HTTP {st}: {body}");
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(format!("failed to revoke key hash={hash} after 3 attempts: {last_err}"))
}

// ---------------------------------------------------------------------------
// Offline unit tests (run in standard CI: cargo test --workspace --locked)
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

    // Duplicate parameter keys in a single challenge are rejected as ambiguous
    let dup = r#"Payment id="ch_1", ID="ch_2", method="tempo""#;
    assert!(parse_www_authenticate_payment([dup]).is_empty());

    // Unrelated or malformed headers return empty
    assert!(parse_www_authenticate_payment([r#"Basic realm="foo""#]).is_empty());
    assert!(parse_www_authenticate_payment([r#"Payment id="unterminated"#]).is_empty());
}

#[test]
fn validates_openrouter_location_urls_strictly() {
    // Valid absolute and relative OpenRouter API paths
    let ok_abs = validate_openrouter_location_url("https://openrouter.ai/api/v1/credits/purchases/abc-123")
        .expect("valid absolute URL");
    assert_eq!(ok_abs.as_str(), "https://openrouter.ai/api/v1/credits/purchases/abc-123");

    let ok_rel = validate_openrouter_location_url("/api/v1/credits/purchases/abc-123?poll=1")
        .expect("valid relative URL");
    assert_eq!(ok_rel.as_str(), "https://openrouter.ai/api/v1/credits/purchases/abc-123?poll=1");

    // Rejected URLs: wrong scheme, foreign host, protocol-relative, raw & percent-encoded dot
    // traversal, port, userinfo, fragment, non-/api/, backslashes, control chars.
    for bad in [
        "",
        "http://openrouter.ai/api/v1/credits/purchases/1",
        "https://evil.example/api/v1/credits/purchases/1",
        "https://openrouter.ai.evil.com/api/v1/credits/purchases/1",
        "//evil.example/api/v1/credits/purchases/1",
        "https://openrouter.ai:8443/api/v1/credits/purchases/1",
        "https://user:pass@openrouter.ai/api/v1/credits/purchases/1",
        "https://openrouter.ai/api/v1/../admin",
        "/api/v1/../admin",
        "https://openrouter.ai/api/%2e%2e/admin",
        "/api/%2e%2e/admin",
        "https://openrouter.ai/api/%2E./admin",
        "/api/.%2e/admin",
        "https://openrouter.ai/api/v1/%2e/purchases",
        "/other/path",
        "https://openrouter.ai/login",
        "https://openrouter.ai/api/v1/credits/purchases/1#frag",
        "/api/v1/credits/purchases/1#frag",
        r"https://openrouter.ai/api/v1/credits\purchases",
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
    assert_eq!(five.total_half_up(), Some(5_250_000));

    // Non-divisible micro amount: 101 micros -> 5% = 5.05 micros
    let frac = compute_five_percent_fee_micros(101).unwrap();
    assert_eq!(frac.fee_floor_micros, 5);
    assert_eq!(frac.fee_half_up_micros, 5);
    assert_eq!(frac.fee_ceil_micros, 6);
    assert_eq!(frac.total_floor(), Some(106));
    assert_eq!(frac.total_ceil(), Some(107));

    // Halfway case: 110 micros -> 5% = 5.5 micros
    let half = compute_five_percent_fee_micros(110).unwrap();
    assert_eq!(half.fee_floor_micros, 5);
    assert_eq!(half.fee_half_up_micros, 6);
    assert_eq!(half.fee_ceil_micros, 6);

    assert!(compute_five_percent_fee_micros(0).is_none());
    assert!(compute_five_percent_fee_micros(-1).is_none());
    assert!(compute_five_percent_fee_micros(i64::MAX).is_none());
}

#[test]
fn parses_positive_usd_amount_strictly() {
    assert_eq!(parse_positive_usd_amount("5").unwrap(), (5, 5_000_000));
    assert!(parse_positive_usd_amount("0").is_err());
    assert!(parse_positive_usd_amount("-5").is_err());
    assert!(parse_positive_usd_amount("5.50").is_err());
    assert!(parse_positive_usd_amount("abc").is_err());
    assert!(parse_positive_usd_amount("99999999999999").is_err());
}

#[test]
fn redacts_key_preview_safely() {
    assert_eq!(redact_key_preview("short"), "[REDACTED]");
    assert_eq!(redact_key_preview("1234567890123"), "[REDACTED]"); // 13 chars -> still redacted
    assert_eq!(redact_key_preview("12345678901234567890"), "[REDACTED]"); // 20 chars -> boundary redacted
    // Multi-byte UTF-8 secret with >20 bytes but <=20 chars must stay fully redacted
    assert_eq!(redact_key_preview("🔑🔑🔑🔑🔑🔑🔑🔑🔑🔑"), "[REDACTED]");
    let preview = redact_key_preview("sk-or-v1-abcdefghijklmnopqrstuvwxyz1234");
    assert_eq!(preview, "sk-or-...1234 (chars=39)");
    assert!(!preview.contains("abcdefgh"));
}

// ---------------------------------------------------------------------------
// Live mainnet probes (ignored by default; run manually with real credentials)
// ---------------------------------------------------------------------------

/// Q1: Verify whether a single Custom OpenRouter management key supports both
/// /api/v1/keys provisioning and billing:write (402 challenge vs 403 forbidden).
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
    let idem_key = Uuid::new_v4().to_string();
    let probe_resp = client
        .post(purchase_url)
        .header("X-Api-Key", &mgmt_key)
        .header("Idempotency-Key", &idem_key)
        .json(&json!({ "credit_amount_usd": "5.00" }))
        .send()
        .await
        .expect("POST purchase probe");
    let probe_status = probe_resp.status();
    let www_auth: Vec<String> = header_strs(probe_resp.headers().get_all("www-authenticate").iter())
        .into_iter()
        .map(String::from)
        .collect();
    let probe_body = probe_resp.text().await.unwrap_or_default();
    println!("[Q1] Unpaid POST /credits/purchases (Idempotency-Key={idem_key}) -> {probe_status}");
    println!("[Q1] WWW-Authenticate headers ({}): {www_auth:?}", www_auth.len());
    println!("[Q1] Body: {probe_body}");

    assert!(credits_status.is_success(), "expected GET /api/v1/credits to succeed, got {credits_status}");
    assert!(keys_status.is_success(), "expected GET /api/v1/keys to succeed, got {keys_status}");
    assert!(
        probe_status.as_u16() == 402 || probe_status.as_u16() == 403,
        "inconclusive Q1 purchase probe: expected 402 (billing:write accepted) or 403 (denied), got {probe_status}: {probe_body}"
    );
}

/// Q2: Verify POST /api/v1/keys expires_at (Z suffix) support, GET /api/v1/keys/{hash}
/// usage reporting, and optional minimal completion smoke test when TEMPO_SPIKE_TEST_MODEL is set.
/// Verifies key revocation (with name-lookup fallback and retries) and fails if cleanup fails.
#[tokio::test]
#[ignore = "live OpenRouter probe; creates and revokes a $0.05 scoped test key"]
async fn spike_q2_key_limits_and_expiry() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let client = hardened_http_client();
    let expires_at = (Utc::now() + ChronoDuration::minutes(5))
        .to_rfc3339_opts(SecondsFormat::Secs, true);
    let key_name = format!("sidefleet-spike-q2-{}", Uuid::new_v4().simple());

    println!("[Q2] Minting $0.05 test key {key_name} with expires_at={expires_at}");
    let create_res = client
        .post(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys"))
        .bearer_auth(&mgmt_key)
        .json(&json!({
            "name": key_name,
            "limit": 0.05,
            "expires_at": expires_at,
        }))
        .send()
        .await;

    let mut test_errs: Vec<String> = Vec::new();
    let mut key_hash: Option<String> = None;
    let mut scoped_key: Option<String> = None;

    match create_res {
        Ok(resp) => {
            let status = resp.status();
            let raw_body = resp.text().await.unwrap_or_default();
            println!("[Q2] POST /api/v1/keys -> {status}");
            match serde_json::from_str::<Value>(&raw_body) {
                Ok(body) => {
                    scoped_key = body.get("key").and_then(Value::as_str).map(String::from);
                    key_hash = body
                        .get("data")
                        .and_then(|d| d.get("hash"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    println!(
                        "[Q2] data.expires_at={:?} data.limit={:?} hash={:?}",
                        body.pointer("/data/expires_at"),
                        body.pointer("/data/limit"),
                        key_hash,
                    );
                    if !status.is_success() {
                        test_errs.push(format!("POST /api/v1/keys returned {status}: {body}"));
                    } else if key_hash.is_none() {
                        test_errs.push(format!(
                            "POST /api/v1/keys returned {status} without /data/hash (will attempt name lookup cleanup)"
                        ));
                    }
                }
                Err(e) => {
                    test_errs.push(format!(
                        "POST /api/v1/keys returned {status} with non-JSON body ({e}): {raw_body}"
                    ));
                }
            }
        }
        Err(e) => {
            test_errs.push(format!("POST /api/v1/keys request error: {e}"));
        }
    }

    // If hash wasn't parsed (e.g. timeout after server created key, or schema mismatch), look it up by name.
    if key_hash.is_none() {
        key_hash = find_key_hash_by_name(&client, &mgmt_key, &key_name).await;
        if let Some(h) = key_hash.as_deref() {
            println!("[Q2] Recovered key hash via paginated GET /api/v1/keys: {h}");
        }
    }

    if test_errs.is_empty() {
        if let (Some(sk), Some(hash)) = (scoped_key.as_deref(), key_hash.as_deref()) {
            if let Ok(model) = std::env::var("TEMPO_SPIKE_TEST_MODEL") {
                println!(
                    "[Q2] Running minimal usage-reporting smoke completion with model={model} using {}",
                    redact_key_preview(sk)
                );
                match client
                    .post(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/chat/completions"))
                    .bearer_auth(sk)
                    .json(&json!({
                        "model": model,
                        "max_tokens": 32,
                        "messages": [{ "role": "user", "content": "Reply with the word ok." }]
                    }))
                    .send()
                    .await
                {
                    Ok(r) => {
                        let st = r.status();
                        let body = r.text().await.unwrap_or_default();
                        println!("[Q2] chat/completions -> {st} (body len={})", body.len());
                        if !st.is_success() {
                            test_errs.push(format!("chat/completions failed with {st}: {body}"));
                        }
                    }
                    Err(e) => test_errs.push(format!("chat/completions error: {e}")),
                }
            }

            match client
                .get(format!("{DEFAULT_OPENROUTER_BASE}/api/v1/keys/{hash}"))
                .bearer_auth(&mgmt_key)
                .send()
                .await
            {
                Ok(r) => {
                    let st = r.status();
                    let body = r.text().await.unwrap_or_default();
                    println!("[Q2] GET /api/v1/keys/{hash} -> {st} body={body}");
                    if !st.is_success() {
                        test_errs.push(format!("GET /api/v1/keys/{hash} failed with {st}: {body}"));
                    }
                }
                Err(e) => test_errs.push(format!("GET /api/v1/keys/{hash} error: {e}")),
            }
        }
    }

    // Always attempt verified cleanup if we have a key hash.
    if let Some(hash) = key_hash.as_deref() {
        if let Err(e) = revoke_key_with_retries(&client, &mgmt_key, hash).await {
            test_errs.push(format!(
                "CLEANUP FAILED for key_name={key_name} hash={hash}: {e}"
            ));
        }
    }

    if !test_errs.is_empty() {
        panic!("Q2 probe encountered errors:\n- {}", test_errs.join("\n- "));
    }
}

/// Q3 (non-spending half) + Q6 recipient comparison: Capture and parse two 402 Payment Required
/// challenges using distinct Idempotency-Key values so we can verify both the exact wire format
/// and whether OpenRouter's deposit recipient is static or per-purchase.
#[tokio::test]
#[ignore = "live OpenRouter 402 quote probe (spends $0.00); set OPENROUTER_MGMT_KEY_FILE or OPENROUTER_MGMT_KEY"]
async fn spike_q3_openrouter_402_challenge_probe() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let raw_amount = std::env::var("TEMPO_SPIKE_AMOUNT_USD").unwrap_or_else(|_| "5".to_string());
    let (amount_usd, amount_micros) =
        parse_positive_usd_amount(&raw_amount).expect("valid positive TEMPO_SPIKE_AMOUNT_USD");
    let purchase_url = std::env::var("TEMPO_SPIKE_PURCHASE_URL")
        .unwrap_or_else(|_| DEFAULT_PURCHASE_URL.to_string());
    let purchase_url = validate_openrouter_location_url(&purchase_url)
        .expect("TEMPO_SPIKE_PURCHASE_URL must be a valid https://openrouter.ai/api/... URL");

    let candidates =
        compute_five_percent_fee_micros(amount_micros).expect("positive credit_micros");
    let amount_str = format!("{amount_usd}.00");
    println!(
        "[Q3] Probing {purchase_url} for credit_amount_usd={amount_str:?} (expected 5% total micros: floor={:?} half_up={:?} ceil={:?})",
        candidates.total_floor(),
        candidates.total_half_up(),
        candidates.total_ceil(),
    );

    let client = hardened_http_client();
    for probe_idx in 1..=2 {
        let idem_key = Uuid::new_v4().to_string();
        let resp = client
            .post(purchase_url.clone())
            .header("X-Api-Key", &mgmt_key)
            .header("Idempotency-Key", &idem_key)
            .json(&json!({ "credit_amount_usd": amount_str }))
            .send()
            .await
            .expect("POST 402 quote probe");

        let status = resp.status();
        let raw_headers: Vec<String> =
            header_strs(resp.headers().get_all("www-authenticate").iter())
                .into_iter()
                .map(String::from)
                .collect();
        let parsed = parse_www_authenticate_payment(raw_headers.iter().map(String::as_str));
        let body = resp.text().await.unwrap_or_default();

        println!("[Q3 #{probe_idx}] Idempotency-Key={idem_key} HTTP status: {status}");
        println!("[Q3 #{probe_idx}] Raw WWW-Authenticate ({}): {raw_headers:?}", raw_headers.len());
        println!("[Q3 #{probe_idx}] Parsed Payment challenges ({}): {parsed:#?}", parsed.len());
        println!("[Q3 #{probe_idx}] Response body: {body}");

        assert_eq!(
            status.as_u16(),
            402,
            "expected 402 Payment Required from unpaid purchase probe #{probe_idx}"
        );
        assert!(
            !parsed.is_empty(),
            "expected at least one valid WWW-Authenticate: Payment challenge header on probe #{probe_idx}"
        );
    }
}

/// Q3/Q6 settlement poll probe: Given a live 202 Location URL in TEMPO_SPIKE_STATUS_URL,
/// poll every 10s up to 30m (overridable via TEMPO_SPIKE_POLL_TIMEOUT_SECS) and record
/// state transitions and real settlement latency.
#[tokio::test]
#[ignore = "live settlement poll probe; set TEMPO_SPIKE_STATUS_URL and OPENROUTER_MGMT_KEY_FILE"]
async fn spike_q3_q6_settlement_poll_probe() {
    let mgmt_key = load_mgmt_key().expect("OpenRouter management key");
    let raw_url = std::env::var("TEMPO_SPIKE_STATUS_URL")
        .expect("set TEMPO_SPIKE_STATUS_URL to the 202 Location URL to poll");
    let status_url = validate_openrouter_location_url(&raw_url)
        .expect("TEMPO_SPIKE_STATUS_URL failed strict OpenRouter Location validation");
    let timeout_secs: u64 = match std::env::var("TEMPO_SPIKE_POLL_TIMEOUT_SECS") {
        Ok(raw) => raw
            .trim()
            .parse()
            .expect("TEMPO_SPIKE_POLL_TIMEOUT_SECS must be a positive integer"),
        Err(_) => DEFAULT_POLL_TIMEOUT_SECS,
    };
    assert!(timeout_secs > 0, "TEMPO_SPIKE_POLL_TIMEOUT_SECS must be > 0");

    let client = hardened_http_client();
    let started = Instant::now();
    let deadline = Duration::from_secs(timeout_secs);

    println!(
        "[Q3-poll] Polling {status_url} every {DEFAULT_POLL_INTERVAL_SECS}s (max {timeout_secs}s)..."
    );
    while started.elapsed() < deadline {
        let resp = client
            .get(status_url.clone())
            .header("X-Api-Key", &mgmt_key)
            .send()
            .await;
        let elapsed_s = started.elapsed().as_secs_f64();
        match resp {
            Ok(r) => {
                let st = r.status();
                let body = r.text().await.unwrap_or_default();
                println!("[Q3-poll +{elapsed_s:.1}s] HTTP {st} body={body}");

                if st.is_client_error() && st.as_u16() != 429 {
                    panic!("settlement poll failed with non-retryable HTTP {st}: {body}");
                }
                if st.is_success() {
                    if let Ok(v) = serde_json::from_str::<Value>(&body) {
                        let state = v
                            .get("status")
                            .or_else(|| v.pointer("/data/status"))
                            .and_then(Value::as_str);
                        match state {
                            Some("credited" | "completed") => {
                                println!(
                                    "[Q3-poll] Reached credited state {state:?} in {elapsed_s:.1}s"
                                );
                                return;
                            }
                            Some("failed" | "expired") => {
                                panic!(
                                    "settlement reached terminal failure state {state:?} after {elapsed_s:.1}s: {body}"
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
            Err(e) => {
                println!("[Q3-poll +{elapsed_s:.1}s] transient request error: {e}");
            }
        }
        tokio::time::sleep(Duration::from_secs(DEFAULT_POLL_INTERVAL_SECS)).await;
    }

    panic!("settlement poll did not reach credited state within {timeout_secs}s");
}
