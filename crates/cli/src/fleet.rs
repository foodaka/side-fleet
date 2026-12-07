//! Shared repo identity and control-plane connection helpers for `sidefleet init`
//! and `sidefleet brief`. Never loads a repo's `.env` and never prints tokens.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Result};

pub const NO_ORIGIN_MSG: &str = "No `origin` remote yet, so Sidefleet machines can't match this repo across machines. Add one with `git remote add origin <url>`.";
pub const LOCAL_ORIGIN_MSG: &str = "The `origin` remote isn't on a git host, so Sidefleet machines can't match this repo across machines.";
pub const NO_CONNECTION_MSG: &str = "Set SIDEFLEET_API_TOKEN (an API token from Settings) and run `sidefleet connect`, or set SIDEFLEET_CONTROL_URL.";

/// The top of the git checkout `dir` is in.
pub fn checkout_root(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|d| d.join(".git").exists())
}

/// Resolve `path` (default: current directory) to `(base_dir, repo_root)`:
/// `base_dir` is the canonical folder itself, and `repo_root` is its git checkout
/// root (or `base_dir` when not inside a git checkout).
pub fn resolve_base_and_root(path: Option<PathBuf>) -> Result<(PathBuf, PathBuf)> {
    let raw = match path {
        Some(p) => p,
        None => std::env::current_dir()?,
    };
    if !raw.exists() {
        bail!("{} does not exist", raw.display());
    }
    if !raw.is_dir() {
        bail!("{} is not a directory", raw.display());
    }
    let base = std::fs::canonicalize(&raw).unwrap_or(raw);
    let root = checkout_root(&base).map(Path::to_path_buf).unwrap_or_else(|| base.clone());
    Ok((base, root))
}

/// Resolve `path` (default: current directory) to the git checkout root, or the
/// canonical folder itself when not inside a git checkout.
pub fn repo_root(path: Option<PathBuf>) -> Result<PathBuf> {
    resolve_base_and_root(path).map(|(_, root)| root)
}

/// Read `remote.origin.url` for the checkout at `root`.
pub fn origin_remote_url(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "--get", "remote.origin.url"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!url.is_empty()).then_some(url)
}

/// Whether the checkout containing `root` has an `origin` remote and its
/// normalised cross-machine identity (None when `origin` is missing or a local path).
pub fn repo_identity(root: &Path) -> (bool, Option<String>) {
    let origin = checkout_root(root).and_then(origin_remote_url);
    let id = origin.as_deref().and_then(sidefleet_worker::detect::identity_for);
    (origin.is_some(), id)
}

/// Parse simple `KEY=VALUE` lines from a worker env file.
pub fn parse_env_file(contents: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

/// Read `~/.sidefleet/worker.env` (or `$SIDEFLEET_CONFIG_DIR/worker.env`) if present.
pub fn read_worker_env() -> Option<HashMap<String, String>> {
    let env_path = crate::worker_env_path();
    if env_path.exists() {
        std::fs::read_to_string(&env_path).ok().map(|s| parse_env_file(&s))
    } else {
        None
    }
}

/// Read a non-empty, trimmed environment variable.
pub fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Control plane URL from `SIDEFLEET_CONTROL_URL`, else `SIDEFLEET_CONTROL` in `worker.env`.
pub fn control_url(worker_env: Option<&HashMap<String, String>>) -> Option<String> {
    env_nonempty("SIDEFLEET_CONTROL_URL").or_else(|| {
        worker_env
            .and_then(|vars| vars.get("SIDEFLEET_CONTROL"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

/// Personal API token from `SIDEFLEET_API_TOKEN`.
pub fn api_token() -> Option<String> {
    env_nonempty("SIDEFLEET_API_TOKEN")
}

/// Control plane URL and API token, when both are configured.
pub fn connection() -> Option<(String, String)> {
    let worker_env = read_worker_env();
    let url = control_url(worker_env.as_ref())?;
    let token = api_token()?;
    Some((url, token))
}

/// Why an HTTP call failed, without the URL (which may hold a password) or token.
pub fn request_error(e: reqwest::Error, timeout_secs: u64) -> String {
    if e.is_timeout() {
        format!("the control plane didn't answer within {timeout_secs} seconds")
    } else if e.is_connect() {
        "couldn't reach the control plane".into()
    } else if e.is_builder() {
        "the control plane's address or the API token isn't valid".into()
    } else if e.is_decode() {
        "invalid JSON response".into()
    } else {
        e.without_url().to_string()
    }
}

#[cfg(test)]
pub(crate) mod test_env {
    use std::ffi::OsString;

    pub static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    pub struct EnvGuard {
        saved: Vec<(String, Option<OsString>)>,
    }

    impl EnvGuard {
        pub fn set(pairs: &[(&str, Option<&str>)]) -> Self {
            let mut saved = Vec::new();
            for (k, v) in pairs {
                saved.push(((*k).to_string(), std::env::var_os(k)));
                match v {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
            Self { saved }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, prev) in &self.saved {
                match prev {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}
