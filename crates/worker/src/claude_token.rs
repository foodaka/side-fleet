//! A one-year Claude Code sign-in: the token `claude setup-token` prints, kept in the
//! worker's settings file (`worker.env`) and handed to the agents the worker starts.
//!
//! Claude Code reads `CLAUDE_CODE_OAUTH_TOKEN` before the login it stores and refreshes
//! itself, so with a token saved, tasks no longer depend on that login staying fresh.
//!
//! The token stays on this machine. It is never logged or sent to the control plane:
//! capabilities only say that there is one, when it was saved and by whom. Removing it
//! takes it off this machine; it does not cancel the token itself.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::RwLock;

use chrono::{DateTime, Utc};
use sidefleet_core::ClaudeToken;

/// The variable Claude Code reads its long-lived token from.
pub const VAR: &str = "CLAUDE_CODE_OAUTH_TOKEN";
const SAVED_AT: &str = "SIDEFLEET_CLAUDE_TOKEN_SAVED_AT";
const SAVED_BY: &str = "SIDEFLEET_CLAUDE_TOKEN_BY";

/// The token as changed while the worker runs: `Some(Some(t))` saved, `Some(None)` removed.
/// `None` until then: the agents get what the worker started with (its environment, which
/// `worker.env` filled in).
static CHANGED: RwLock<Option<Option<String>>> = RwLock::new(None);

fn changed() -> Option<Option<String>> {
    CHANGED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_changed(v: Option<String>) {
    *CHANGED.write().unwrap_or_else(|e| e.into_inner()) = Some(v);
}

/// The token Claude Code runs with here, if there is one.
pub fn current() -> Option<String> {
    match changed() {
        Some(t) => t,
        None => std::env::var(VAR).ok().filter(|v| !v.trim().is_empty()),
    }
}

/// Give a command the token as it is now.
pub fn apply(cmd: &mut tokio::process::Command) {
    match changed() {
        Some(Some(t)) => {
            cmd.env(VAR, t);
        }
        Some(None) => {
            cmd.env_remove(VAR);
        }
        None => {}
    }
}

/// The token in `claude setup-token`'s output.
pub fn find_token(text: &str) -> Option<String> {
    let re = regex::Regex::new(r"sk-ant-oat\d+-[A-Za-z0-9_\-]{20,}").expect("valid regex");
    re.find(text).map(|m| m.as_str().to_string())
}

/// What this machine says about its token, for the page.
pub fn status(env_file: Option<&Path>) -> Option<ClaudeToken> {
    let token = current()?;
    let saved = env_file.and_then(|p| std::fs::read_to_string(p).ok()).map(|t| values(&t)).unwrap_or_default();
    let removable = saved.get(VAR) == Some(&token);
    Some(ClaudeToken {
        saved_at: saved.get(SAVED_AT).filter(|_| removable).and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc)),
        by: saved.get(SAVED_BY).filter(|_| removable).cloned(),
        removable,
    })
}

/// Save `token` in the settings file at `env_file` (replacing one saved before) and use it
/// for every agent started from now on.
pub fn save(env_file: &Path, token: &str, by: Option<&str>, now: DateTime<Utc>) -> std::io::Result<()> {
    let old = read_or_empty(env_file)?;
    let mut text = without_token(&old);
    text.push_str(&format!("{VAR}={token}\n{SAVED_AT}={}\n", now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
    if let Some(by) = by.map(login).filter(|b| !b.is_empty()) {
        text.push_str(&format!("{SAVED_BY}={by}\n"));
    }
    write_private(env_file, &text)?;
    set_changed(Some(token.to_string()));
    Ok(())
}

/// Take the token out of the settings file, and stop giving it to agents.
pub fn remove(env_file: &Path) -> std::io::Result<()> {
    let old = read_or_empty(env_file)?;
    let text = without_token(&old);
    if text != old {
        write_private(env_file, &text)?;
    }
    set_changed(None);
    Ok(())
}

fn read_or_empty(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// A login as it may stand unquoted in the file.
fn login(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(64).collect()
}

/// The variable a settings line sets.
fn key_of(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let line = line.strip_prefix("export ").unwrap_or(line);
    line.split_once('=').map(|(k, _)| k.trim())
}

/// The settings file without the token's lines, ending in a newline when not empty.
fn without_token(text: &str) -> String {
    let mut out: String = text.lines().filter(|l| !matches!(key_of(l), Some(VAR | SAVED_AT | SAVED_BY))).map(|l| format!("{l}\n")).collect();
    if out.trim().is_empty() {
        out.clear();
    }
    out
}

/// The values the file sets, unquoted.
fn values(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let k = key_of(l)?;
            let v = l.split_once('=')?.1.trim();
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))).unwrap_or(v);
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// Write `text` to `path`, readable only by this user, replacing it in one step.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("worker.env"), uuid::Uuid::new_v4()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    if let Err(e) = f.write_all(text.as_bytes()).and_then(|_| f.sync_all()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "sk-ant-oat01-Abc_def-0123456789abcdefghijKLMNOP";

    #[test]
    fn reads_the_token_out_of_setup_token_output() {
        let out = "\n✓ Long-lived authentication token created successfully!\n\nYour OAuth token (valid for 1 year):\n\nsk-ant-oat01-Abc_def-0123456789abcdefghijKLMNOP\n\nStore this token securely.";
        assert_eq!(find_token(out).as_deref(), Some(TOKEN));
        assert_eq!(find_token("Paste code here if prompted >"), None);
        assert_eq!(find_token("sk-ant-oat01-short"), None);
    }

    #[test]
    fn saving_keeps_other_settings_and_replaces_an_older_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("worker.env");
        std::fs::write(&path, "SIDEFLEET_CONTROL=https://example.test\nexport CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-old\n# keep me\nSIDEFLEET_PARALLEL=2").unwrap();
        let now = DateTime::parse_from_rfc3339("2026-12-20T09:00:00Z").unwrap().with_timezone(&Utc);
        save(&path, TOKEN, Some("octo cat!"), now).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            format!("SIDEFLEET_CONTROL=https://example.test\n# keep me\nSIDEFLEET_PARALLEL=2\nCLAUDE_CODE_OAUTH_TOKEN={TOKEN}\nSIDEFLEET_CLAUDE_TOKEN_SAVED_AT=2026-12-20T09:00:00Z\nSIDEFLEET_CLAUDE_TOKEN_BY=octocat\n")
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(current().as_deref(), Some(TOKEN));

        let s = status(Some(&path)).unwrap();
        assert!(s.removable);
        assert_eq!(s.saved_at, Some(now));
        assert_eq!(s.by.as_deref(), Some("octocat"));

        remove(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "SIDEFLEET_CONTROL=https://example.test\n# keep me\nSIDEFLEET_PARALLEL=2\n");
        assert_eq!(current(), None);
        assert_eq!(status(Some(&path)), None);
        // Nothing left to remove: no error, the file stays as it is.
        remove(&path).unwrap();
        assert!(dir.path().read_dir().unwrap().count() == 1, "no temporary files left behind");
    }

    #[test]
    fn lines_and_values() {
        assert_eq!(key_of("  export CLAUDE_CODE_OAUTH_TOKEN = x"), Some(VAR));
        assert_eq!(key_of("# a comment"), None);
        let v = values("A=\"quoted\"\nB='single'\nC=plain\n# D=no");
        assert_eq!(v["A"], "quoted");
        assert_eq!(v["B"], "single");
        assert_eq!(v["C"], "plain");
        assert!(!v.contains_key("D"));
        assert_eq!(without_token("CLAUDE_CODE_OAUTH_TOKEN=x\n"), "");
    }
}
