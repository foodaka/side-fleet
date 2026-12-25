//! OpenRouter API client for budgeted benchmarks:
//! - `GET /credits` (advisory balance)
//! - `GET /models` (coding model catalog, advertised ONLY in `capabilities.openrouter_budget.models`)
//! - `POST /keys` (scoped per-run key with hard USD limit and optional `expires_at`)
//! - `GET /keys/{hash}` (authoritative billed USD)
//! - `DELETE /keys/{hash}` (revocation)
//! - `GET /keys` (startup orphan sweep scoped strictly to `sf-run-<install_id>-*`)

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use sidefleet_core::SecretString;
use uuid::Uuid;

use crate::budget::{install_key_prefix, micros_to_usd, usd_to_micros, KeyLedger};

pub const DEFAULT_OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// Curated fallback prefixes of coding-capable providers on OpenRouter when filtering `/models`.
const CODING_MODEL_PREFIXES: &[&str] = &[
    "anthropic/claude-",
    "openai/gpt-",
    "openai/o3",
    "openai/o4",
    "google/gemini-",
    "deepseek/deepseek-",
    "qwen/qwen",
    "moonshotai/kimi-",
    "x-ai/grok-",
];

#[derive(Debug, Clone)]
pub struct MintedKey {
    pub hash: String,
    pub key: SecretString,
    pub name: String,
    pub limit_micros: i64,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct KeyUsage {
    pub usage_micros: i64,
    pub limit_micros: Option<i64>,
    pub expired: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ListedKey {
    pub hash: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub usage: f64,
    #[serde(default)]
    pub limit: Option<f64>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub struct OpenRouterClient {
    http: Client,
    base_url: String,
}

impl OpenRouterClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self> {
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .context("build OpenRouter HTTP client")?;
        Ok(Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_string(),
        })
    }

    pub fn default_client() -> Result<Self> {
        Self::new(DEFAULT_OPENROUTER_BASE_URL)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// Fetch remaining OpenRouter credit balance in USD microdollars (advisory).
    pub async fn get_credits(&self, mgmt_key: &SecretString) -> Result<i64> {
        #[derive(Deserialize)]
        struct Resp {
            data: CreditsData,
        }
        #[derive(Deserialize)]
        struct CreditsData {
            total_credits: f64,
            total_usage: f64,
        }
        let r = self
            .http
            .get(self.url("/credits"))
            .bearer_auth(mgmt_key.expose_secret())
            .send()
            .await
            .context("GET /credits failed")?;
        if !r.status().is_success() {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            bail!("OpenRouter GET /credits returned {status}: {}", sidefleet_core::redact(&body));
        }
        let parsed: Resp = r.json().await.context("parse /credits")?;
        let remaining = (parsed.data.total_credits - parsed.data.total_usage).max(0.0);
        Ok(usd_to_micros(remaining))
    }

    /// Fetch coding models from `GET /models` and return `openrouter/<id>` strings.
    pub async fn list_coding_models(&self) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Resp {
            data: Vec<ModelItem>,
        }
        #[derive(Deserialize)]
        struct ModelItem {
            id: String,
        }
        let r = self
            .http
            .get(self.url("/models"))
            .send()
            .await
            .context("GET /models failed")?;
        if !r.status().is_success() {
            bail!("OpenRouter GET /models returned {}", r.status());
        }
        let parsed: Resp = r.json().await.context("parse /models")?;
        let mut models: Vec<String> = parsed
            .data
            .into_iter()
            .map(|m| m.id)
            .filter(|id| {
                !id.ends_with(":free")
                    && CODING_MODEL_PREFIXES.iter().any(|p| id.starts_with(p))
            })
            .map(|id| format!("openrouter/{id}"))
            .collect();
        models.sort();
        models.dedup();
        Ok(models)
    }

    /// Mint a scoped per-run OpenRouter API key with a hard USD limit and optional `expires_at`.
    pub async fn mint_key(
        &self,
        mgmt_key: &SecretString,
        name: &str,
        limit_micros: i64,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<MintedKey> {
        #[derive(Deserialize)]
        struct Resp {
            key: String,
            data: KeyData,
        }
        #[derive(Deserialize)]
        struct KeyData {
            hash: String,
            #[serde(default)]
            expires_at: Option<DateTime<Utc>>,
        }
        let limit_usd = micros_to_usd(limit_micros);
        let mut body = json!({
            "name": name,
            "limit": limit_usd,
        });
        if let Some(exp) = expires_at {
            body["expires_at"] = json!(exp.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        }
        let r = self
            .http
            .post(self.url("/keys"))
            .bearer_auth(mgmt_key.expose_secret())
            .json(&body)
            .send()
            .await
            .context("POST /keys failed")?;
        if !r.status().is_success() {
            let status = r.status();
            let text = r.text().await.unwrap_or_default();
            bail!("OpenRouter POST /keys returned {status}: {}", sidefleet_core::redact(&text));
        }
        let parsed: Resp = r.json().await.context("parse POST /keys")?;
        if parsed.key.trim().is_empty() || parsed.data.hash.trim().is_empty() {
            return Err(anyhow!("OpenRouter POST /keys returned empty key or hash"));
        }
        Ok(MintedKey {
            hash: parsed.data.hash,
            key: SecretString::new(parsed.key),
            name: name.to_string(),
            limit_micros,
            expires_at: parsed.data.expires_at.or(expires_at),
        })
    }

    /// Read authoritative billed usage for a scoped key.
    pub async fn get_key_usage(&self, mgmt_key: &SecretString, hash: &str) -> Result<KeyUsage> {
        #[derive(Deserialize)]
        struct Resp {
            data: UsageData,
        }
        #[derive(Deserialize)]
        struct UsageData {
            #[serde(default)]
            usage: f64,
            #[serde(default)]
            limit: Option<f64>,
            #[serde(default)]
            expires_at: Option<DateTime<Utc>>,
        }
        let r = self
            .http
            .get(self.url(&format!("/keys/{hash}")))
            .bearer_auth(mgmt_key.expose_secret())
            .send()
            .await
            .context("GET /keys/{hash} failed")?;
        if !r.status().is_success() {
            let status = r.status();
            let text = r.text().await.unwrap_or_default();
            bail!("OpenRouter GET /keys/{hash} returned {status}: {}", sidefleet_core::redact(&text));
        }
        let parsed: Resp = r.json().await.context("parse GET /keys/{hash}")?;
        let expired = parsed
            .data
            .expires_at
            .map(|t| t <= Utc::now())
            .unwrap_or(false);
        Ok(KeyUsage {
            usage_micros: usd_to_micros(parsed.data.usage.max(0.0)),
            limit_micros: parsed.data.limit.map(|l| usd_to_micros(l.max(0.0))),
            expired,
        })
    }

    /// Revoke a scoped key (treats 404 as already revoked).
    pub async fn delete_key(&self, mgmt_key: &SecretString, hash: &str) -> Result<()> {
        let r = self
            .http
            .delete(self.url(&format!("/keys/{hash}")))
            .bearer_auth(mgmt_key.expose_secret())
            .send()
            .await
            .context("DELETE /keys/{hash} failed")?;
        if r.status() == reqwest::StatusCode::NOT_FOUND || r.status().is_success() {
            return Ok(());
        }
        let status = r.status();
        let text = r.text().await.unwrap_or_default();
        bail!("OpenRouter DELETE /keys/{hash} returned {status}: {}", sidefleet_core::redact(&text));
    }

    /// List all existing keys across paginated OpenRouter pages (100 per page).
    pub async fn list_keys(&self, mgmt_key: &SecretString) -> Result<Vec<ListedKey>> {
        #[derive(Deserialize)]
        struct Resp {
            data: Vec<ListedKey>,
        }
        let mut all = Vec::new();
        let mut offset = 0usize;
        for _ in 0..50 {
            let path = if offset == 0 {
                "/keys".to_string()
            } else {
                format!("/keys?offset={offset}")
            };
            let r = self
                .http
                .get(self.url(&path))
                .bearer_auth(mgmt_key.expose_secret())
                .send()
                .await
                .context("GET /keys failed")?;
            if !r.status().is_success() {
                let status = r.status();
                let text = r.text().await.unwrap_or_default();
                bail!("OpenRouter GET /keys returned {status}: {}", sidefleet_core::redact(&text));
            }
            let parsed: Resp = r.json().await.context("parse GET /keys")?;
            let count = parsed.data.len();
            all.extend(parsed.data);
            if count < 100 {
                break;
            }
            offset += count;
        }
        Ok(all)
    }
}

/// Startup orphan reaper (R3): revokes ONLY keys matching THIS installation's exact
/// `sf-run-<install_id>-*` prefix that do not belong to any active run.
/// Returns the hashes that were revoked (along with their final usage in micros).
pub async fn reap_orphan_keys(
    client: &OpenRouterClient,
    mgmt_key: &SecretString,
    install_id: &str,
    key_ledger: &KeyLedger,
    active_run_ids: &HashSet<Uuid>,
) -> Result<Vec<(String, String, i64)>> {
    let prefix = install_key_prefix(install_id);
    let active_run8s: HashSet<String> = active_run_ids
        .iter()
        .map(|id| id.simple().to_string()[..8].to_string())
        .collect();

    let remote_keys = client.list_keys(mgmt_key).await?;
    let mut reaped = Vec::new();

    let local_by_name: std::collections::HashMap<String, crate::budget::KeyLedgerEntry> = key_ledger
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.key_name.clone(), e))
        .collect();

    for k in remote_keys {
        if !k.name.starts_with(&prefix) {
            continue;
        }
        // Key name format: sf-run-<install_id>-<run8>-<attempt>
        let rest = &k.name[prefix.len()..];
        let run8 = rest.split('-').next().unwrap_or("");
        if active_run8s.contains(run8) {
            continue;
        }
        let usage_micros = usd_to_micros(k.usage.max(0.0));
        if let Err(e) = client.delete_key(mgmt_key, &k.hash).await {
            tracing::warn!(key = %k.name, hash = %k.hash, error = %e, "failed to revoke orphan OpenRouter key");
            continue;
        }
        if let Some(local) = local_by_name.get(&k.name) {
            let _ = key_ledger.mark_revoking(&k.name, Some(usage_micros), true, local.spend_reported);
            if local.spend_reported {
                let _ = key_ledger.remove_by_name(&k.name);
            }
        }
        reaped.push((k.hash, k.name, usage_micros));
    }

    // Retry any pending local ledger entries that were not already revoked above.
    if let Ok(local_entries) = key_ledger.list() {
        for e in local_entries {
            if active_run_ids.contains(&e.run_id) {
                continue;
            }
            if let Some(hash) = &e.key_hash {
                if !e.revoked {
                    let usage = match e.usage_micros {
                        Some(u) => Some(u),
                        None => client.get_key_usage(mgmt_key, hash).await.ok().map(|u| u.usage_micros),
                    };
                    if let Some(u) = usage {
                        let _ = key_ledger.mark_revoking(&e.key_name, Some(u), false, e.spend_reported);
                        if client.delete_key(mgmt_key, hash).await.is_ok() {
                            let _ = key_ledger.mark_revoking(&e.key_name, Some(u), true, e.spend_reported);
                            reaped.push((hash.clone(), e.key_name.clone(), u));
                        }
                    }
                }
                if e.revoked && e.spend_reported {
                    let _ = key_ledger.remove_by_name(&e.key_name);
                }
            } else {
                let _ = key_ledger.remove_by_name(&e.key_name);
            }
        }
    }

    Ok(reaped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, State};
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    use crate::budget::{format_key_name, load_or_create_install_id};

    #[derive(Default)]
    struct MockOrState {
        keys: Vec<ListedKey>,
        deleted: Vec<String>,
        fail_delete_once: bool,
    }

    async fn mock_openrouter(state: Arc<Mutex<MockOrState>>) -> String {
        let app = Router::new()
            .route(
                "/credits",
                get(|| async {
                    Json(json!({ "data": { "total_credits": 25.0, "total_usage": 5.0 } }))
                }),
            )
            .route(
                "/keys",
                get(|State(s): State<Arc<Mutex<MockOrState>>>| async move {
                    let keys = s.lock().unwrap().keys.clone();
                    Json(json!({ "data": keys.iter().map(|k| json!({
                        "hash": k.hash,
                        "name": k.name,
                        "disabled": k.disabled,
                        "usage": k.usage,
                        "limit": k.limit,
                    })).collect::<Vec<_>>() }))
                })
                .post(|State(s): State<Arc<Mutex<MockOrState>>>, Json(body): Json<Value>| async move {
                    let name = body["name"].as_str().unwrap().to_string();
                    let limit = body["limit"].as_f64();
                    let hash = format!("hash_{}", Uuid::new_v4().simple());
                    s.lock().unwrap().keys.push(ListedKey {
                        hash: hash.clone(),
                        name,
                        disabled: false,
                        usage: 0.42,
                        limit,
                        expires_at: None,
                    });
                    Json(json!({
                        "key": format!("sk-or-v1-{}", Uuid::new_v4().simple()),
                        "data": { "hash": hash }
                    }))
                }),
            )
            .route(
                "/keys/{hash}",
                get(|State(s): State<Arc<Mutex<MockOrState>>>, AxumPath(hash): AxumPath<String>| async move {
                    let k = s.lock().unwrap().keys.iter().find(|k| k.hash == hash).cloned().unwrap();
                    Json(json!({ "data": { "usage": k.usage, "limit": k.limit } }))
                })
                .delete(|State(s): State<Arc<Mutex<MockOrState>>>, AxumPath(hash): AxumPath<String>| async move {
                    let mut guard = s.lock().unwrap();
                    if guard.fail_delete_once {
                        guard.fail_delete_once = false;
                        return (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "transient"})));
                    }
                    guard.deleted.push(hash.clone());
                    guard.keys.retain(|k| k.hash != hash);
                    (axum::http::StatusCode::OK, Json(json!({ "deleted": true })))
                }),
            )
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn r3_orphan_reaper_isolates_workers_with_shared_hostname_prefix() {
        let state = Arc::new(Mutex::new(MockOrState::default()));
        let base = mock_openrouter(state.clone()).await;
        let client = OpenRouterClient::new(base).unwrap();
        let mgmt = SecretString::new("sk-or-v1-mgmt-test-key-1234567890");

        // Two distinct worker dirs (representing e.g. marks-macbook and marks-mac-mini).
        let dir_macbook = tempfile::tempdir().unwrap();
        let dir_mini = tempfile::tempdir().unwrap();
        let id_macbook = load_or_create_install_id(dir_macbook.path()).unwrap();
        let id_mini = load_or_create_install_id(dir_mini.path()).unwrap();
        assert_ne!(id_macbook, id_mini);

        let run_macbook = Uuid::new_v4();
        let run_mini = Uuid::new_v4();
        let k_macbook = client
            .mint_key(&mgmt, &format_key_name(&id_macbook, run_macbook, 1), 2_000_000, None)
            .await
            .unwrap();
        let k_mini = client
            .mint_key(&mgmt, &format_key_name(&id_mini, run_mini, 1), 2_000_000, None)
            .await
            .unwrap();

        // macbook restarts with no active runs -> must reap ONLY macbook's orphan key, NOT mini's!
        let reaped = reap_orphan_keys(
            &client,
            &mgmt,
            &id_macbook,
            &KeyLedger::new(dir_macbook.path().to_path_buf()),
            &HashSet::new(),
        )
        .await
        .unwrap();

        assert_eq!(reaped.len(), 1);
        assert_eq!(reaped[0].0, k_macbook.hash);
        let remaining: Vec<String> = state.lock().unwrap().keys.iter().map(|k| k.hash.clone()).collect();
        assert_eq!(remaining, vec![k_mini.hash]);
    }

    #[tokio::test]
    async fn credits_mint_usage_and_revoke_retry() {
        let state = Arc::new(Mutex::new(MockOrState { fail_delete_once: true, ..Default::default() }));
        let base = mock_openrouter(state.clone()).await;
        let client = OpenRouterClient::new(base).unwrap();
        let mgmt = SecretString::new("sk-or-v1-mgmt-test-key-1234567890");

        let credits = client.get_credits(&mgmt).await.unwrap();
        assert_eq!(credits, 20_000_000);

        let minted = client.mint_key(&mgmt, "sf-run-abcdef0123456789-11223344-1", 3_000_000, None).await.unwrap();
        let usage = client.get_key_usage(&mgmt, &minted.hash).await.unwrap();
        assert_eq!(usage.usage_micros, 420_000);

        // First delete fails transiently, second succeeds.
        assert!(client.delete_key(&mgmt, &minted.hash).await.is_err());
        client.delete_key(&mgmt, &minted.hash).await.unwrap();
        assert!(state.lock().unwrap().keys.is_empty());
    }
}
