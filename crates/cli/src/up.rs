//! `sidefleet up`: the control plane and a worker on one machine, from one command. It
//! brings its own Postgres (in Docker) unless `DATABASE_URL` is set, picks free ports, and
//! opens the page signed in with a one-time link. `sidefleet open` makes a fresh link for
//! whatever `up` or `serve` runs here; `sidefleet key` prints the developer key.

use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::{config_dir, random_token, server_env_path, which, write_private};

/// The port `up` tries first for the page, then the next few.
pub const DEFAULT_PORT: u16 = 7373;
/// The port its own Postgres prefers. Never 5432, so a Postgres already there is left alone.
const PG_PORT: u16 = 55432;
/// Where `up` keeps its own database's connection string (in `server.env`). Not
/// `DATABASE_URL`, so a later `up` can still tell when the user set one.
const UP_DB_VAR: &str = "SIDEFLEET_UP_DATABASE_URL";

/// The running control plane on this machine, for `sidefleet open`.
pub fn state_path() -> PathBuf {
    config_dir().join("running.json")
}

pub fn write_state(local_url: &str) {
    let v = json!({"url": local_url, "pid": std::process::id()});
    if let Err(e) = write_private(&state_path(), &v.to_string()) {
        tracing::debug!(error = %e, "could not save the running state");
    }
}

/// Where its own database keeps its files.
pub fn pg_dir() -> PathBuf {
    config_dir().join("pg")
}

fn container_name() -> String {
    // One per config folder, so a second setup (SIDEFLEET_CONFIG_DIR) gets its own.
    let h = sidefleet_server::auth::sha256_hex(&config_dir().to_string_lossy());
    format!("sidefleet-up-db-{}", &h[..10])
}

fn docker(args: &[&str]) -> std::io::Result<std::process::Output> {
    Command::new("docker").args(args).output()
}

/// Whether nothing listens on `port`, for `host` and for every address. macOS lets
/// 127.0.0.1:N bind while another process (Docker Desktop, say) holds 0.0.0.0:N, so a
/// check on `host` alone can call a taken port free.
fn port_free(host: &str, port: u16) -> bool {
    TcpListener::bind((host, port)).is_ok() && (host == "0.0.0.0" || TcpListener::bind(("0.0.0.0", port)).is_ok())
}

/// Start something on the first free port that works: `pick` chooses a free port, avoiding
/// the ones already tried, and `run` tries it. Docker can still find a port taken that our
/// check called free (its own allocator, a container that is stopping), so a port it says is
/// already allocated moves on to the next, up to five tries. 5432 is never used.
fn start_on_free_port(mut pick: impl FnMut(&[u16]) -> Option<u16>, mut run: impl FnMut(u16) -> std::result::Result<(), String>) -> Result<u16> {
    const TRIES: usize = 5;
    let mut avoid = vec![5432];
    for attempt in 1..=TRIES {
        let port = pick(&avoid).context("no free port for the database")?;
        match run(port) {
            Ok(()) => return Ok(port),
            Err(e) if e.contains("port is already allocated") && attempt < TRIES => avoid.push(port),
            Err(e) => bail!("Could not start a database in Docker: {e}"),
        }
    }
    unreachable!("the last try returns or fails")
}

/// A port nothing listens on, trying `preferred` first, then the next ones.
pub fn free_port(host: &str, preferred: u16, avoid: &[u16]) -> Option<u16> {
    (preferred..preferred.saturating_add(50))
        .filter(|p| !avoid.contains(p))
        .find(|p| port_free(host, *p))
        .or_else(|| TcpListener::bind((host, 0)).ok().and_then(|l| l.local_addr().ok()).map(|a| a.port()).filter(|p| !avoid.contains(p)))
}

/// The database to use: `DATABASE_URL` when set, else our own Postgres in Docker (started
/// or created). Returns the URL and a one-line note for the banner.
pub async fn database() -> Result<(String, String)> {
    if let Ok(url) = std::env::var("DATABASE_URL") {
        if !url.trim().is_empty() {
            return Ok((url, "from DATABASE_URL".into()));
        }
    }
    if !which("docker") {
        bail!("Docker isn't installed. Install Docker (or Docker Desktop) and run `sidefleet up` again, or set DATABASE_URL to a Postgres you already have.");
    }
    let name = container_name();
    let info = docker(&["info", "--format", "{{.ServerVersion}}"]).context("running docker")?;
    if !info.status.success() {
        bail!("Docker is installed but not running. Start Docker and run `sidefleet up` again, or set DATABASE_URL to a Postgres you already have.");
    }
    let saved = std::env::var(UP_DB_VAR).ok().filter(|u| !u.trim().is_empty());
    let state = docker(&["inspect", "-f", "{{.State.Running}}", &name])?;
    let url = match (state.status.success(), saved) {
        (true, Some(url)) => {
            if String::from_utf8_lossy(&state.stdout).trim() != "true" {
                let out = docker(&["start", &name])?;
                if !out.status.success() {
                    bail!("Could not start the database container {name}: {}", String::from_utf8_lossy(&out.stderr).trim());
                }
            }
            url
        }
        (exists, saved) => {
            if exists {
                // A container without its saved settings: start it over (its files stay).
                let _ = docker(&["rm", "-f", &name]);
            }
            // The data folder keeps the password it was made with: reuse the saved one, or
            // set aside files whose password nobody kept.
            let password = match saved.as_deref().and_then(saved_password) {
                Some(p) => p,
                None => {
                    if std::fs::read_dir(pg_dir()).is_ok_and(|mut d| d.next().is_some()) {
                        let aside = config_dir().join(format!("pg.old-{}", chrono_stamp()));
                        std::fs::rename(pg_dir(), &aside).with_context(|| format!("moving {} aside", pg_dir().display()))?;
                        eprintln!("Kept an earlier database's files in {} (their password wasn't saved).", tilde(&aside));
                    }
                    random_token()
                }
            };
            std::fs::create_dir_all(pg_dir()).with_context(|| format!("creating {}", pg_dir().display()))?;
            let volume = format!("{}:/var/lib/postgresql/data", pg_dir().display());
            let pw = format!("POSTGRES_PASSWORD={password}");
            let port = start_on_free_port(
                |avoid| free_port("127.0.0.1", PG_PORT, avoid),
                |port| {
                    let publish = format!("127.0.0.1:{port}:5432");
                    let out = docker(&[
                        "run", "-d", "--name", &name, "--restart", "unless-stopped", "-e", "POSTGRES_USER=sidefleet", "-e", &pw, "-e", "POSTGRES_DB=sidefleet",
                        "-p", &publish, "-v", &volume, "postgres:16-alpine",
                    ])
                    .map_err(|e| e.to_string())?;
                    if out.status.success() {
                        return Ok(());
                    }
                    // Don't leave a half-made container behind to block the next try.
                    let _ = docker(&["rm", "-f", &name]);
                    Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
                },
            )?;
            let url = format!("postgres://sidefleet:{password}@127.0.0.1:{port}/sidefleet");
            set_private_var(&server_env_path(), UP_DB_VAR, &url)?;
            std::env::set_var(UP_DB_VAR, &url);
            url
        }
    };
    // Up to a minute for a first start (it initialises its files).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        match sidefleet_server::connect_and_migrate(&url).await {
            Ok(pool) => {
                pool.close().await;
                break;
            }
            Err(e) if tokio::time::Instant::now() >= deadline => {
                bail!("The database in Docker ({name}) didn't come up: {e:#}. `docker logs {name}` shows why.");
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
    let port = url.rsplit_once(':').and_then(|(_, p)| p.split('/').next()).unwrap_or("?").to_string();
    Ok((url, format!("its own, on port {port}; data in {}", tilde(&pg_dir()))))
}

/// The password in a saved `postgres://user:password@host/db` URL.
fn saved_password(url: &str) -> Option<String> {
    let rest = url.strip_prefix("postgres://")?;
    let (creds, _) = rest.split_once('@')?;
    creds.split_once(':').map(|(_, p)| p.to_string()).filter(|p| !p.is_empty())
}

fn chrono_stamp() -> String {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs().to_string()).unwrap_or_default()
}

/// Set `key=value` in a private env file, replacing an earlier line for `key`.
pub fn set_private_var(path: &Path, key: &str, value: &str) -> Result<()> {
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = existing.lines().filter(|l| !l.starts_with(&format!("{key}="))).map(str::to_string).collect();
    lines.push(format!("{key}={value}"));
    write_private(path, &(lines.join("\n") + "\n"))
}

/// `~/…` for paths in the home folder.
pub fn tilde(p: &Path) -> String {
    let home = super::home();
    match p.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Open `url` in the browser: `$BROWSER` when set, else the system's opener. False when
/// nothing could be started (a headless machine).
pub fn open_browser(url: &str) -> bool {
    let cmd = match std::env::var("BROWSER").ok().filter(|b| !b.trim().is_empty()) {
        Some(b) => Some(b),
        None if cfg!(target_os = "macos") => Some("open".into()),
        None if cfg!(target_os = "linux") && (std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()) => Some("xdg-open".into()),
        None => None,
    };
    let Some(cmd) = cmd else { return false };
    Command::new(cmd).arg(url).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok()
}

/// The address the banner may advertise to other machines: only when the server is bound to
/// one they can reach.
pub fn advertised(bound: SocketAddr, lan: Option<String>) -> Option<String> {
    let ip = bound.ip();
    if ip.is_loopback() {
        None
    } else if ip.is_unspecified() {
        lan.filter(|l| !l.starts_with("127."))
    } else {
        Some(ip.to_string())
    }
}

/// `sidefleet open`: a fresh one-time link for the control plane running here.
pub async fn open() -> Result<()> {
    let (url, key) = local_target()?;
    let http = reqwest::Client::builder().timeout(Duration::from_secs(5)).build()?;
    let r = http.post(format!("{url}/v1/auth/links")).bearer_auth(&key).send().await;
    let r = match r {
        Ok(r) => r,
        Err(_) => bail!("Nothing answers at {url}. Start it with `sidefleet up`."),
    };
    if !r.status().is_success() {
        bail!("The control plane at {url} said {} (an older version without sign-in links?). Sign in with the key from `sidefleet key`.", r.status());
    }
    let v: Value = r.json().await?;
    let path = v["path"].as_str().context("no link in the answer")?;
    if open_browser(&format!("{url}{path}")) {
        println!("Opened the page, signed in. The link works once, for 60 seconds.");
    } else {
        println!("Couldn't open a browser here. Open {url}/ and sign in with the key from `sidefleet key`.");
    }
    Ok(())
}

/// The local address and developer key of the control plane `up` or `serve` runs here.
fn local_target() -> Result<(String, String)> {
    let key = std::env::var("SIDEFLEET_DEV_KEY").ok().filter(|k| !k.trim().is_empty()).context("No developer key yet. Start Sidefleet with `sidefleet up` first.")?;
    let url = std::fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["url"].as_str().map(str::to_string))
        .unwrap_or_else(|| format!("http://127.0.0.1:{DEFAULT_PORT}"));
    Ok((url.trim_end_matches('/').to_string(), key))
}

/// `sidefleet key`: the developer key, for scripts.
pub fn key() -> Result<()> {
    match std::env::var("SIDEFLEET_DEV_KEY").ok().filter(|k| !k.trim().is_empty()) {
        Some(k) => {
            println!("{k}");
            Ok(())
        }
        None => bail!("No developer key yet. Start Sidefleet with `sidefleet up`; it saves one to {}.", server_env_path().display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reachable_bind_address_is_advertised() {
        let lan = || Some("10.1.2.3".to_string());
        assert_eq!(advertised("127.0.0.1:7373".parse().unwrap(), lan()), None);
        assert_eq!(advertised("0.0.0.0:7373".parse().unwrap(), lan()), Some("10.1.2.3".into()));
        assert_eq!(advertised("0.0.0.0:7373".parse().unwrap(), Some("127.0.0.1".into())), None);
        assert_eq!(advertised("10.9.9.9:7373".parse().unwrap(), lan()), Some("10.9.9.9".into()));
    }

    #[test]
    fn a_port_held_on_every_address_is_not_free() {
        let held = TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let p = held.local_addr().unwrap().port();
        assert!(!port_free("127.0.0.1", p), "taken on 0.0.0.0, so taken");
        assert_ne!(free_port("127.0.0.1", p, &[]), Some(p));
    }

    #[test]
    fn a_port_docker_says_is_taken_moves_on_to_the_next() {
        // Docker refuses the first two ports; the third works.
        let mut tried = Vec::new();
        let port = start_on_free_port(
            |avoid| (55432..55500).find(|p| !avoid.contains(p)),
            |p| {
                tried.push(p);
                if tried.len() < 3 { Err(format!("Bind for 0.0.0.0:{p} failed: port is already allocated")) } else { Ok(()) }
            },
        )
        .unwrap();
        assert_eq!(tried, [55432, 55433, 55434]);
        assert_eq!(port, 55434);

        // Any other failure stops at once.
        let mut n = 0;
        let err = start_on_free_port(|_| Some(55432), |_| {
            n += 1;
            Err("no such image".into())
        })
        .unwrap_err();
        assert_eq!(n, 1);
        assert!(err.to_string().contains("no such image"));

        // And it gives up after five taken ports.
        let mut n = 0;
        let err = start_on_free_port(|avoid| (55432..55500).find(|p| !avoid.contains(p)), |_| {
            n += 1;
            Err("port is already allocated".into())
        })
        .unwrap_err();
        assert_eq!(n, 5);
        assert!(err.to_string().contains("already allocated"));
        // 5432 is never offered.
        start_on_free_port(|avoid| { assert!(avoid.contains(&5432)); Some(55432) }, |_| Ok(())).unwrap();
    }

    #[test]
    fn saved_passwords_are_read_back() {
        assert_eq!(saved_password("postgres://sidefleet:abc123@127.0.0.1:55432/sidefleet").as_deref(), Some("abc123"));
        assert_eq!(saved_password("postgres://sidefleet@127.0.0.1/x"), None);
    }

    #[test]
    fn free_ports_skip_taken_and_avoided_ones() {
        let taken = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let p = taken.local_addr().unwrap().port();
        let got = free_port("127.0.0.1", p, &[]).unwrap();
        assert_ne!(got, p);
        assert_ne!(free_port("127.0.0.1", 5432, &[5432]).unwrap(), 5432);
    }
}
