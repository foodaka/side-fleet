//! Push to the iPhone app through Apple (APNs): the signing key, the phones that asked, and sending.
//!
//! The same rule as web push: a message holds the task's title and why it waits, never agent output.
//! Unlike web push it isn't encrypted for the phone, so Apple can read that much.

use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{DateTime, Utc};
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::attention::Reason;
use crate::push::{clip, Delivery, WAITING_ON_ITEM, WAITING_ON_TASK};
use crate::tenancy::DEFAULT_ORG;

/// The app this control plane pushes to when `SIDEFLEET_APNS_TOPIC` is unset.
pub const DEFAULT_TOPIC: &str = "xyz.sidefleet.ios";
/// Apple refuses tokens older than an hour, and new ones more often than every 20 minutes.
const JWT_SECS: i64 = 40 * 60;
/// How long Apple keeps trying to reach a phone that's off.
const TTL_SECS: i64 = 24 * 3600;
/// Phones per viewer; the oldest go first.
const MAX_PER_VIEWER: i64 = 20;

/// An APNs auth key and who it belongs to.
#[derive(Clone)]
pub struct Apns {
    key: SigningKey,
    key_id: String,
    team_id: String,
    /// The app's bundle id.
    topic: String,
    /// Where to send; tests stand in for Apple.
    pub production_url: String,
    pub sandbox_url: String,
    jwt: Arc<Mutex<Option<(i64, String)>>>,
}

impl Apns {
    /// `key` is the `.p8` file's text, or base64 of it (one line, for a platform's secrets).
    pub fn new(key: &str, key_id: &str, team_id: &str, topic: &str) -> anyhow::Result<Self> {
        let pem = if key.contains("BEGIN PRIVATE KEY") {
            // Secrets stores like to keep newlines as `\n`.
            key.replace("\\n", "\n")
        } else {
            STANDARD.decode(key.trim()).ok().and_then(|b| String::from_utf8(b).ok()).ok_or_else(|| anyhow::anyhow!("SIDEFLEET_APNS_KEY is not a .p8 key, or base64 of one"))?
        };
        let key = SigningKey::from_pkcs8_pem(pem.trim()).map_err(|_| anyhow::anyhow!("SIDEFLEET_APNS_KEY is not a P-256 private key"))?;
        Ok(Self {
            key,
            key_id: key_id.into(),
            team_id: team_id.into(),
            topic: topic.into(),
            production_url: "https://api.push.apple.com".into(),
            sandbox_url: "https://api.sandbox.push.apple.com".into(),
            jwt: Arc::default(),
        })
    }

    /// Whether Apple would take this key for that build. An app that doesn't say is taken at its word.
    pub fn serves(&self, app: Option<&str>) -> bool {
        app.is_none_or(|a| a == self.topic)
    }

    /// The provider token, signed again when the last one is getting old.
    fn token(&self, now: i64) -> String {
        let mut held = self.jwt.lock().unwrap();
        if let Some((_, t)) = held.as_ref().filter(|(at, _)| now - at < JWT_SECS) {
            return t.clone();
        }
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "ES256", "kid": self.key_id}).to_string());
        let claims = URL_SAFE_NO_PAD.encode(json!({"iss": self.team_id, "iat": now}).to_string());
        let input = format!("{header}.{claims}");
        let sig: Signature = self.key.sign(input.as_bytes());
        let t = format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()));
        *held = Some((now, t.clone()));
        t
    }
}

/// A phone, as the app registers it.
#[derive(Debug, Clone, Deserialize)]
pub struct Phone {
    /// Its APNs device token, in hex.
    pub token: String,
    /// A development build: Apple's sandbox knows it, production doesn't.
    #[serde(default)]
    pub sandbox: bool,
    /// The bundle ID of the build that asks.
    #[serde(default)]
    pub app: Option<String>,
}

/// It goes into a URL, so it may only be what Apple hands out.
pub fn check(token: &str) -> Result<(), &'static str> {
    if (64..=200).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("token is not an APNs device token")
    }
}

/// Whoever signed in on the phone last gets its notifications.
pub async fn save(pool: &PgPool, viewer: Uuid, phone: &Phone) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO push_phones (token, viewer_id, sandbox) VALUES ($1, $2, $3)
         ON CONFLICT (token) DO UPDATE SET viewer_id = EXCLUDED.viewer_id, sandbox = EXCLUDED.sandbox, created_at = now()",
    )
    .bind(phone.token.to_ascii_lowercase())
    .bind(viewer)
    .bind(phone.sandbox)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM push_phones WHERE viewer_id = $1 AND token NOT IN
           (SELECT token FROM push_phones WHERE viewer_id = $1 ORDER BY created_at DESC LIMIT $2)",
    )
    .bind(viewer)
    .bind(MAX_PER_VIEWER)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Forget a phone. Only its own viewer can.
pub async fn delete(pool: &PgPool, viewer: Uuid, token: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM push_phones WHERE token = $1 AND viewer_id = $2").bind(token.to_ascii_lowercase()).bind(viewer).execute(pool).await?;
    Ok(())
}

pub async fn forget(pool: &PgPool, token: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM push_phones WHERE token = $1").bind(token).execute(pool).await?;
    Ok(())
}

fn read(rows: &[sqlx::postgres::PgRow]) -> Vec<(Uuid, Phone)> {
    rows.iter().map(|r| (r.get("viewer_id"), Phone { token: r.get("token"), sandbox: r.get("sandbox"), app: None })).collect()
}

/// Phones, and whose they are, that hear about a task: the same people as [`crate::push::recipients`].
pub async fn recipients(pool: &PgPool, org: Uuid, root: Uuid, since: DateTime<Utc>, held: bool) -> sqlx::Result<Vec<(Uuid, Phone)>> {
    let rows = sqlx::query(&format!("SELECT p.viewer_id, p.token, p.sandbox FROM push_phones p {WAITING_ON_TASK}"))
        .bind(org)
        .bind(root)
        .bind(since)
        .bind(Uuid::nil())
        .bind(DEFAULT_ORG)
        .bind(held)
        .fetch_all(pool)
        .await?;
    Ok(read(&rows))
}

/// The same for an inbox item that isn't a task, as [`crate::push::recipients_for`].
pub async fn recipients_for(pool: &PgPool, org: Uuid, owner: Option<Uuid>, item: Uuid, since: DateTime<Utc>) -> sqlx::Result<Vec<(Uuid, Phone)>> {
    let rows = sqlx::query(&format!("SELECT p.viewer_id, p.token, p.sandbox FROM push_phones p {WAITING_ON_ITEM}"))
        .bind(org)
        .bind(item)
        .bind(since)
        .bind(Uuid::nil())
        .bind(DEFAULT_ORG)
        .bind(owner)
        .fetch_all(pool)
        .await?;
    Ok(read(&rows))
}

/// What the phone shows. The category picks the buttons under it (ios/Sidefleet/App/Notifier.swift).
pub fn payload(org: Uuid, id: Uuid, title: &str, reason: Reason, machine: bool, badge: usize) -> serde_json::Value {
    let held = reason == Reason::ApprovalNeeded;
    let category = match reason {
        Reason::Finished => "finished",
        Reason::ApprovalNeeded => "held",
        _ => "task",
    };
    json!({
        "aps": {
            "alert": {"title": clip(title, 120), "body": reason.label()},
            "sound": "default",
            "badge": badge,
            "thread-id": id,
            "category": category,
            // An agent stands still until someone answers.
            "interruption-level": if held { "time-sensitive" } else { "active" },
        },
        "id": id,
        // It may not be the org the app is showing.
        "org": org,
        "kind": if machine { "machine" } else { "task" },
    })
}

/// Hand a message for one phone to Apple. `id` replaces an earlier message about the same task.
pub async fn send(http: &reqwest::Client, apns: &Apns, phone: &Phone, id: Uuid, payload: &serde_json::Value) -> Delivery {
    let now = Utc::now().timestamp();
    let base = if phone.sandbox { &apns.sandbox_url } else { &apns.production_url };
    let r = http
        .post(format!("{base}/3/device/{}", phone.token))
        .header(reqwest::header::AUTHORIZATION, format!("bearer {}", apns.token(now)))
        .header("apns-topic", &apns.topic)
        .header("apns-push-type", "alert")
        .header("apns-priority", "10")
        .header("apns-expiration", (now + TTL_SECS).to_string())
        .header("apns-collapse-id", id.to_string())
        .json(payload)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    let r = match r {
        Ok(r) => r,
        Err(e) => return Delivery::Failed(e.without_url().to_string()),
    };
    let status = r.status();
    if status.is_success() {
        return Delivery::Sent;
    }
    let why = r.json::<serde_json::Value>().await.ok().and_then(|v| v["reason"].as_str().map(str::to_string)).unwrap_or_default();
    // The app was removed, or the address isn't one for this app.
    if status.as_u16() == 410 || matches!(why.as_str(), "BadDeviceToken" | "DeviceTokenNotForTopic" | "Unregistered") {
        return Delivery::Gone;
    }
    Delivery::Failed(format!("Apple answered {status} {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::pkcs8::{EncodePrivateKey, LineEnding};

    fn pem() -> String {
        SigningKey::random(&mut rand::rngs::OsRng).to_pkcs8_pem(LineEnding::LF).unwrap().to_string()
    }

    #[test]
    fn a_key_reads_as_a_file_as_one_line_and_as_base64() {
        let p = pem();
        for k in [p.clone(), p.replace('\n', "\\n"), STANDARD.encode(&p)] {
            assert!(Apns::new(&k, "KEY", "TEAM", DEFAULT_TOPIC).is_ok(), "{k}");
        }
        assert!(Apns::new("nope", "KEY", "TEAM", DEFAULT_TOPIC).is_err());
    }

    #[test]
    fn the_provider_token_is_signed_and_kept_for_a_while() {
        use p256::ecdsa::{signature::Verifier, VerifyingKey};
        let a = Apns::new(&pem(), "KEY123", "TEAM456", DEFAULT_TOPIC).unwrap();
        let t = a.token(1_000_000);
        assert_eq!(a.token(1_000_000 + JWT_SECS - 1), t, "Apple refuses a new one too soon");
        assert_ne!(a.token(1_000_000 + JWT_SECS), t);
        let parts: Vec<&str> = t.split('.').collect();
        let read = |s: &str| serde_json::from_slice::<serde_json::Value>(&URL_SAFE_NO_PAD.decode(s).unwrap()).unwrap();
        assert_eq!(read(parts[0]), json!({"alg": "ES256", "kid": "KEY123"}));
        assert_eq!(read(parts[1]), json!({"iss": "TEAM456", "iat": 1_000_000}));
        let sig = Signature::from_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
        VerifyingKey::from(&a.key).verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).expect("signature verifies");
    }

    #[test]
    fn only_device_tokens_reach_the_url() {
        assert!(check(&"ab".repeat(32)).is_ok());
        for bad in ["", "abc", &"zz".repeat(32), &format!("{}/../x", "ab".repeat(32))] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }
}
