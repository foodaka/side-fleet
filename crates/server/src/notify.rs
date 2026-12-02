//! Messages to whoever runs a hosted control plane: a Telegram message for every
//! new sign-up and for each org's first machine, first task and first finished task
//! ([`crate::activation`]). Optional (`TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID`).
//! Sending happens in the background and never holds up or fails a request.

use crate::activation::Milestone;
use crate::{AppState, Telegram};

/// `login` signed in for the first time.
pub fn new_user(state: &AppState, login: &str, email: Option<&str>) {
    let Some(tg) = state.config.telegram.clone() else { return };
    let pool = state.pool.clone();
    let (login, email) = (login.to_string(), email.map(str::to_string));
    tokio::spawn(async move {
        let users: Option<i64> = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&pool).await.ok();
        let text = [
            Some("Sidefleet: new sign-up".to_string()),
            Some(format!("GitHub: {login} (https://github.com/{login})")),
            email.map(|e| format!("Email: {e}")),
            users.map(|n| format!("Users: {n}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        send(&tg, &text).await;
    });
}

/// The org `slug` reached `m` for the first time, `since_sign_up` after the org was
/// created. Called from the background task that recorded it.
pub async fn milestone(state: &AppState, slug: &str, m: Milestone, since_sign_up: chrono::Duration) {
    let Some(tg) = &state.config.telegram else { return };
    send(tg, &milestone_text(slug, m, since_sign_up)).await;
}

fn milestone_text(slug: &str, m: Milestone, since_sign_up: chrono::Duration) -> String {
    format!("Sidefleet: {slug} {} ({} after signing up)", m.done(), how_long(since_sign_up))
}

/// "under a minute", "41 minutes", "5 hours", "3 days": rounded down.
fn how_long(d: chrono::Duration) -> String {
    let mins = d.num_minutes().max(0) as u64;
    match mins {
        0 => "under a minute".into(),
        1..120 => sidefleet_core::plural(mins, "minute"),
        120..2880 => sidefleet_core::plural(mins / 60, "hour"),
        _ => sidefleet_core::plural(mins / 1440, "day"),
    }
}

async fn send(tg: &Telegram, text: &str) {
    let Ok(http) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build() else { return };
    let url = format!("{}/bot{}/sendMessage", tg.api_url.trim_end_matches('/'), tg.bot_token);
    let body = serde_json::json!({ "chat_id": tg.chat_id, "text": text, "disable_web_page_preview": true });
    match http.post(url).json(&body).send().await {
        Ok(r) if r.status().is_success() => {}
        Ok(r) => tracing::warn!(status = %r.status(), "telegram message was refused"),
        // The URL carries the bot token: keep it out of the log.
        Err(e) => tracing::warn!(error = %e.without_url(), "telegram message failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn milestone_messages_say_how_long_after_sign_up() {
        assert_eq!(
            milestone_text("acme", Milestone::MachineConnected, Duration::minutes(41)),
            "Sidefleet: acme connected its first machine (41 minutes after signing up)"
        );
        assert_eq!(how_long(Duration::seconds(59)), "under a minute");
        assert_eq!(how_long(Duration::seconds(-3)), "under a minute");
        assert_eq!(how_long(Duration::minutes(1)), "1 minute");
        assert_eq!(how_long(Duration::minutes(119)), "119 minutes");
        assert_eq!(how_long(Duration::minutes(150)), "2 hours");
        assert_eq!(how_long(Duration::hours(47)), "47 hours");
        assert_eq!(how_long(Duration::days(3) + Duration::hours(5)), "3 days");
    }
}
