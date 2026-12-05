//! Agents whose sign-in expired on this machine, and signing them in again.
//!
//! A task whose agent fails at once with an authentication error marks that agent signed
//! out (in the capabilities the control plane holds), so the machine takes no more tasks
//! for it. [`recheck`] asks the agent's own CLI, cheaply, whether it is signed in again.
//!
//! The page can also ask the machine to sign the agent in ([`run`]): the worker runs the
//! agent's own sign-in command in a pseudo-terminal and relays it to the control plane:
//! the link it prints (opened in the person's browser), and a code they paste back if the
//! CLI asks for one. The link and the code are never logged or written anywhere, and the
//! worker never reads or writes the agent's credential files: only its CLI does.

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::time::Duration;

use chrono::Utc;
use sidefleet_core::{Agent, Capabilities, SignInJob, SignInUpdate, SignedOut};
use tokio::sync::{mpsc, Mutex};

use crate::client::ControlClient;

/// How often signed-out agents are rechecked: every three minutes, or
/// `SIDEFLEET_SIGNIN_RECHECK_SECS` (tests).
pub fn recheck_every() -> Duration {
    let secs = std::env::var("SIDEFLEET_SIGNIN_RECHECK_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(180);
    Duration::from_secs(secs)
}
/// How long a sign-in from the page may take.
pub const SIGN_IN_LIMIT: Duration = Duration::from_secs(300);

/// Mark `agent` signed out on this machine (once).
pub fn mark(caps: &mut Capabilities, agent: Agent, message: &str) {
    if !caps.is_signed_out(agent) {
        caps.signed_out.push(SignedOut { agent, since: Utc::now(), message: message.chars().take(300).collect() });
    }
}

pub fn clear(caps: &mut Capabilities, agent: Agent) -> bool {
    let before = caps.signed_out.len();
    caps.signed_out.retain(|s| s.agent != agent);
    caps.signed_out.len() != before
}

/// Each agent's executable, from the worker's settings.
#[derive(Debug, Clone, Copy)]
pub struct Bins<'a> {
    pub claude: &'a str,
    pub codex: &'a str,
    pub opencode: &'a str,
    pub antigravity: &'a str,
}

impl<'a> Bins<'a> {
    /// The executable for `agent`.
    pub fn of(&self, agent: Agent) -> &'a str {
        match agent {
            Agent::Claude => self.claude,
            Agent::Codex => self.codex,
            Agent::Opencode => self.opencode,
            Agent::Antigravity => self.antigravity,
        }
    }
}

/// Whether `agent`'s CLI says it is signed in, without running a prompt.
pub async fn signed_in(agent: Agent, bin: &str) -> bool {
    let mut cmd = crate::detect::agent_command(bin);
    match agent {
        Agent::Claude => cmd.args(["auth", "status", "--json"]),
        Agent::Codex => cmd.args(["login", "status"]),
        Agent::Opencode => cmd.args(["auth", "list"]),
        // Lists the models the Google sign-in offers; fails with "authentication required".
        Agent::Antigravity => cmd.arg("models"),
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(20), cmd.output()).await else { return false };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    match agent {
        Agent::Claude => claude_status_ok(&text, Utc::now()),
        Agent::Codex => format!("{text}{}", String::from_utf8_lossy(&out.stderr)).contains("Logged in"),
        Agent::Opencode => true,
        Agent::Antigravity => !crate::detect::antigravity_models(&text).is_empty(),
    }
}

/// `claude auth status --json`: logged in, and the login (if it says when) not expired.
pub fn claude_status_ok(json: &str, now: chrono::DateTime<Utc>) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return false };
    if v.get("loggedIn").and_then(|b| b.as_bool()) != Some(true) {
        return false;
    }
    let expires = match v.get("loginExpiresAt") {
        Some(serde_json::Value::String(s)) => chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&Utc)),
        Some(serde_json::Value::Number(n)) => n.as_i64().and_then(|ms| chrono::DateTime::from_timestamp_millis(if ms < 100_000_000_000 { ms * 1000 } else { ms })),
        _ => None,
    };
    expires.is_none_or(|t| t > now)
}

/// Clear the mark of every signed-out agent that is signed in again. True when one cleared.
pub async fn recheck(caps: &Mutex<Capabilities>, bins: Bins<'_>) -> bool {
    let agents: Vec<Agent> = caps.lock().await.signed_out.iter().map(|s| s.agent).collect();
    let mut cleared = false;
    for a in agents {
        if signed_in(a, bins.of(a)).await {
            tracing::info!(agent = %a, "signed in again");
            cleared |= clear(&mut *caps.lock().await, a);
        }
    }
    cleared
}

// ---- signing in from the page ----

/// The arguments of `agent`'s own sign-in. Codex uses device sign-in, which works on a
/// machine without a browser; Antigravity's terminal sign-in prints a Google link and
/// asks for the code the page shows after it, then exits.
fn sign_in_args(agent: Agent) -> Option<&'static [&'static str]> {
    match agent {
        Agent::Claude => Some(&["auth", "login"]),
        Agent::Codex => Some(&["login", "--device-auth"]),
        Agent::Antigravity => Some(&["acp", "--login"]),
        // Its sign-in asks which provider first, interactively.
        Agent::Opencode => None,
    }
}

/// Terminal escapes (colours, cursor moves, hyperlinks) out of CLI output.
pub fn strip_ansi(s: &str) -> String {
    let re = regex::Regex::new(r"\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[@-_]").expect("valid regex");
    re.replace_all(s, "").replace('\r', "\n")
}

/// The first https link in `text`, once it is complete: something must follow it, since a
/// long link can arrive split across two reads of the terminal.
pub fn find_link(text: &str) -> Option<String> {
    let re = regex::Regex::new(r#"https://[^\s"'<>`]+"#).expect("valid regex");
    re.find(text).filter(|m| m.end() < text.len()).map(|m| m.as_str().trim_end_matches(['.', ',', ')']).to_string())
}

/// A one-time code to type on the sign-in page (device sign-in), like `ABCD-12345`.
pub fn find_user_code(text: &str) -> Option<String> {
    let re = regex::Regex::new(r"\b[A-Z0-9]{4}-[A-Z0-9]{4,5}\b").expect("valid regex");
    re.find(text).map(|m| m.as_str().to_string())
}

/// Whether the CLI is asking for the code the sign-in page shows.
pub fn asks_for_code(text: &str) -> bool {
    let l = text.to_lowercase();
    (l.contains("paste") || l.contains("enter")) && l.contains("code")
}

/// Sign `job.agent` in on this machine, relaying to the control plane, and clear its mark
/// when it works. Runs to the end (success, failure, cancel or the time limit); true when
/// the agent is signed in.
pub async fn run(client: ControlClient, job: SignInJob, bin: String, caps: std::sync::Arc<Mutex<Capabilities>>) -> bool {
    let update = |state: &str, link: Option<String>, user_code: Option<String>, message: Option<String>| SignInUpdate {
        state: state.into(),
        link,
        user_code,
        message,
    };
    // Already signed in (signed in on the machine meanwhile, or a mark that was wrong): say so
    // and run nothing. Starting a sign-in can drop the login an agent has (Codex's does).
    let result = if signed_in(job.agent, &bin).await { Ok(()) } else { sign_in(&client, &job, &bin).await };
    let ok = match &result {
        Ok(()) => signed_in(job.agent, &bin).await,
        Err(_) => false,
    };
    let last = if ok {
        clear(&mut *caps.lock().await, job.agent);
        update("done", None, None, None)
    } else {
        let why = match result {
            Err(e) => e,
            Ok(()) => format!("{} still isn't signed in on this machine.", job.agent.display_name()),
        };
        update("failed", None, None, Some(why))
    };
    tracing::info!(agent = %job.agent, ok, "sign-in from the page ended");
    let _ = client.sign_in_update(job.id, &last).await;
    ok
}

/// Start `agent`'s sign-in in a pseudo-terminal: the process, what it prints, and a way to
/// type into it.
fn open_sign_in(agent: Agent, bin: &str, args: &[&str]) -> Result<(tokio::process::Child, mpsc::Receiver<String>, std::fs::File), String> {
    // Wide, so the link isn't wrapped across lines.
    let size = nix::pty::Winsize { ws_row: 50, ws_col: 1000, ws_xpixel: 0, ws_ypixel: 0 };
    let pty = nix::pty::openpty(Some(&size), None).map_err(|e| format!("Could not open a terminal for the sign-in: {e}"))?;
    let (master, slave): (OwnedFd, OwnedFd) = (pty.master, pty.slave);
    let fd = |f: &OwnedFd| f.try_clone().map(Stdio::from).map_err(|e| format!("Could not set up the sign-in: {e}"));
    let mut cmd = crate::detect::agent_command(bin);
    cmd.args(args).stdin(fd(&slave)?).stdout(fd(&slave)?).stderr(fd(&slave)?).process_group(0).kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| format!("Could not start `{}`: {e}", agent.sign_in_command()))?;
    drop(slave);
    // The terminal's output, read on a thread (the file is blocking).
    let (tx, rx) = mpsc::channel::<String>(64);
    let mut reader = std::fs::File::from(master.try_clone().map_err(|e| e.to_string())?);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.blocking_send(String::from_utf8_lossy(&buf[..n]).to_string()).is_err() {
                break;
            }
        }
    });
    Ok((child, rx, std::fs::File::from(master)))
}

/// What the start of a real sign-in shows the relay, for checking against the real CLIs.
/// Stops it before anything is signed in: it never types a code.
#[derive(Debug, Default)]
pub struct Probe {
    pub link: Option<String>,
    pub asks_for_code: bool,
    pub user_code: Option<String>,
}

pub async fn probe(agent: Agent, bin: &str, wait: Duration) -> Result<Probe, String> {
    let args = sign_in_args(agent).ok_or("no sign-in from the page for this agent")?;
    let (mut child, mut rx, _writer) = open_sign_in(agent, bin, args)?;
    let deadline = tokio::time::Instant::now() + wait;
    let mut seen = String::new();
    let mut p = Probe::default();
    while let Ok(Some(chunk)) = tokio::time::timeout_at(deadline, rx.recv()).await {
        seen.push_str(&strip_ansi(&chunk));
        p.link = p.link.or_else(|| find_link(&seen));
        p.user_code = p.user_code.or_else(|| find_user_code(&seen));
        p.asks_for_code |= asks_for_code(&seen);
        if p.link.is_some() && (p.asks_for_code || p.user_code.is_some()) {
            break;
        }
    }
    let _ = child.kill().await;
    Ok(p)
}

/// Run the sign-in command in a pseudo-terminal until it exits. Err says what went wrong,
/// for the person; never the CLI's output, which may hold the code.
async fn sign_in(client: &ControlClient, job: &SignInJob, bin: &str) -> Result<(), String> {
    let name = job.agent.display_name();
    let Some(args) = sign_in_args(job.agent) else {
        return Err(format!("{name} can't be signed in from the page. Run `{}` on this machine.", job.agent.sign_in_command()));
    };
    let (mut child, mut rx, mut writer) = open_sign_in(job.agent, bin, args)?;

    let deadline = tokio::time::Instant::now() + SIGN_IN_LIMIT;
    let mut seen = String::new();
    let (mut link_sent, mut code_asked, mut output_done) = (false, false, false);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            chunk = rx.recv(), if !output_done => {
                let Some(chunk) = chunk else {
                    output_done = true;
                    continue;
                };
                seen.push_str(&strip_ansi(&chunk));
                if seen.len() > 64 * 1024 {
                    seen.drain(..seen.len() - 32 * 1024);
                }
                if !link_sent {
                    if let Some(link) = find_link(&seen) {
                        link_sent = true;
                        let user_code = find_user_code(&seen);
                        let _ = client.sign_in_update(job.id, &SignInUpdate { state: "link".into(), link: Some(link), user_code, message: None }).await;
                    }
                }
                if link_sent && !code_asked && asks_for_code(&seen) {
                    code_asked = true;
                    let _ = client.sign_in_update(job.id, &SignInUpdate { state: "needs_code".into(), ..Default::default() }).await;
                }
            }
            status = child.wait() => {
                return match status {
                    Ok(s) if s.success() => Ok(()),
                    Ok(s) => Err(format!("`{}` stopped ({s}). Try again, or run it on this machine.", job.agent.sign_in_command())),
                    Err(e) => Err(format!("Could not wait for the sign-in: {e}")),
                };
            }
            _ = tick.tick() => {
                if tokio::time::Instant::now() >= deadline {
                    let _ = child.kill().await;
                    return Err("Nobody finished signing in within 5 minutes.".into());
                }
                match client.sign_in_control(job.id).await {
                    Ok(c) if c.cancelled => {
                        let _ = child.kill().await;
                        return Err("The sign-in was cancelled.".into());
                    }
                    Ok(c) => {
                        if let Some(code) = c.code {
                            let code = code.trim().to_string();
                            // Typed in like a person would, then forgotten.
                            if writer.write_all(format!("{code}\r").as_bytes()).and_then(|_| writer.flush()).is_err() {
                                return Err("Could not pass the code to the sign-in.".into());
                            }
                            let _ = client.sign_in_update(job.id, &SignInUpdate { state: "working".into(), ..Default::default() }).await;
                        }
                    }
                    Err(e) => tracing::debug!(error = %e, "sign-in control poll failed"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_status_needs_a_live_login() {
        let now = Utc::now();
        assert!(claude_status_ok(r#"{"loggedIn": true}"#, now));
        assert!(!claude_status_ok(r#"{"loggedIn": false}"#, now));
        assert!(!claude_status_ok("not json", now));
        let later = (now + chrono::Duration::hours(1)).to_rfc3339();
        let earlier = (now - chrono::Duration::hours(1)).to_rfc3339();
        assert!(claude_status_ok(&format!(r#"{{"loggedIn": true, "loginExpiresAt": "{later}"}}"#), now));
        assert!(!claude_status_ok(&format!(r#"{{"loggedIn": true, "loginExpiresAt": "{earlier}"}}"#), now), "expired");
        let ms = (now - chrono::Duration::hours(1)).timestamp_millis();
        assert!(!claude_status_ok(&format!(r#"{{"loggedIn": true, "loginExpiresAt": {ms}}}"#), now));
    }

    #[test]
    fn reads_links_codes_and_prompts_out_of_terminal_output() {
        let out = "\x1b[1mOpening browser…\x1b[0m\r\nIf it didn't open, visit: \x1b]8;;https://example.com/oauth?x=1\x07https://example.com/oauth?x=1\x1b]8;;\x07\r\nPaste code here if prompted > ";
        let clean = strip_ansi(out);
        assert_eq!(find_link(&clean).as_deref(), Some("https://example.com/oauth?x=1"));
        // A link still arriving isn't taken yet.
        assert_eq!(find_link("visit: https://example.com/oauth?client=abc"), None);
        assert_eq!(find_link("visit: https://example.com/oauth?client=abc\n").as_deref(), Some("https://example.com/oauth?client=abc"));
        assert!(asks_for_code(&clean));
        assert_eq!(find_user_code("Enter this one-time code: WXYZ-12345 at https://x.example/device"), Some("WXYZ-12345".into()));
        assert!(!asks_for_code("Signing in…"));
    }

    #[test]
    fn marks_are_set_once_and_cleared() {
        let mut caps = Capabilities::default();
        mark(&mut caps, Agent::Claude, "Failed to authenticate");
        mark(&mut caps, Agent::Claude, "again");
        assert_eq!(caps.signed_out.len(), 1);
        assert!(caps.is_signed_out(Agent::Claude));
        assert!(clear(&mut caps, Agent::Claude));
        assert!(!clear(&mut caps, Agent::Claude));
    }

    /// Against the real CLIs on this machine, up to the link and the code prompt, then stopped
    /// before anything is typed. Claude Code keeps its login meanwhile; Codex's sign-in drops
    /// the login it has as it starts, so Codex is only looked at where it is signed out.
    /// Run by hand with `--ignored` where they're installed.
    #[tokio::test]
    #[ignore]
    async fn the_real_sign_ins_print_what_the_relay_reads() {
        let claude = probe(Agent::Claude, "claude", Duration::from_secs(20)).await.unwrap();
        let link = claude.link.expect("Claude Code printed a sign-in link");
        assert!(link.starts_with("https://claude.ai/oauth/authorize?") || link.starts_with("https://console.anthropic.com/"), "{}", link.split('?').next().unwrap());
        // The whole link: Claude Code prints it twice (plain, and as a terminal hyperlink), and
        // the relay must not take a piece of it.
        assert!(link.len() > "https://claude.ai/oauth/authorize?".len() + 20, "{} chars", link.len());
        assert!(claude.asks_for_code, "Claude Code asks for the code");
        // Starting Codex's sign-in drops the login it has, so only look where it is signed out
        // already (as it is whenever the page offers a sign-in).
        if !signed_in(Agent::Codex, "codex").await {
            let codex = probe(Agent::Codex, "codex", Duration::from_secs(20)).await.unwrap();
            let link = codex.link.expect("Codex printed a sign-in link");
            eprintln!("codex link: {}", link.split('?').next().unwrap());
            assert!(link.starts_with("https://"), "{}", link.split('?').next().unwrap());
            assert!(codex.user_code.is_some(), "Codex shows a code to type on the sign-in page");
        }
    }
}
