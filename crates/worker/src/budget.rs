//! Worker-local budget policy, atomic spend/reservation ledger, persistent install ID,
//! key WAL ledger, and budget error classification.
//!
//! All state lives under `config_dir()` (`~/.sidefleet` or `SIDEFLEET_CONFIG_DIR`).
//! The OpenRouter management key is stored ONLY in `config_dir()/openrouter-mgmt.key` (0600)
//! and never read from `worker.env` or `std::env`.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sidefleet_core::SecretString;
use uuid::Uuid;

pub const DEFAULT_MAX_BUDGET_USD: f64 = 20.0;
pub const DEFAULT_MAX_DAILY_SPEND_USD: f64 = 50.0;
pub const MICROS_PER_USD: f64 = 1_000_000.0;

/// `~/.sidefleet`, or `SIDEFLEET_CONFIG_DIR` when set and non-empty.
pub fn config_dir() -> PathBuf {
    match std::env::var_os("SIDEFLEET_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".sidefleet"),
    }
}

pub fn mgmt_key_path(dir: &Path) -> PathBuf {
    dir.join("openrouter-mgmt.key")
}

pub fn policy_path(dir: &Path) -> PathBuf {
    dir.join("budget-policy.json")
}

pub fn ledger_path(dir: &Path) -> PathBuf {
    dir.join("budget-ledger.json")
}

pub fn keys_ledger_path(dir: &Path) -> PathBuf {
    dir.join("openrouter-keys.json")
}

pub fn install_id_path(dir: &Path) -> PathBuf {
    dir.join("worker-install-id")
}

pub fn usd_to_micros(usd: f64) -> i64 {
    (usd * MICROS_PER_USD).round() as i64
}

pub fn micros_to_usd(micros: i64) -> f64 {
    (micros as f64) / MICROS_PER_USD
}

/// Write a file atomically (temp file in same dir -> fsync -> rename -> dir fsync)
/// with 0600 permissions on Unix.
pub fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| anyhow!("no parent dir for {}", path.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        Uuid::new_v4().simple()
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).with_context(|| format!("open {}", tmp.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path).with_context(|| format!("rename {} -> {}", tmp.display(), path.display()))?;
    if let Ok(d) = File::open(parent) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Load the OpenRouter management key directly from `config_dir/openrouter-mgmt.key`.
/// Never reads from environment variables.
pub fn load_management_key(dir: &Path) -> Result<Option<SecretString>> {
    let path = mgmt_key_path(dir);
    if !path.exists() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path)?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            bail!(
                "{} has unsafe permissions {:04o}; run `chmod 600 {}`",
                path.display(),
                mode,
                path.display()
            );
        }
    }
    let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(SecretString::new(trimmed.to_string())))
}

/// Persist the OpenRouter management key with 0600 permissions.
pub fn save_management_key(dir: &Path, key: &str) -> Result<()> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        bail!("management key cannot be empty");
    }
    atomic_write_private(&mgmt_key_path(dir), format!("{trimmed}\n").as_bytes())
}

/// Return this installation's persistent random install ID (16 lowercase hex chars = 64 bits),
/// generating and persisting it once if missing.
pub fn load_or_create_install_id(dir: &Path) -> Result<String> {
    let path = install_id_path(dir);
    if let Ok(existing) = fs::read_to_string(&path) {
        let id = existing.trim().to_ascii_lowercase();
        if id.len() >= 16 && id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(id);
        }
    }
    // 16 hex chars = 64 bits of CSPRNG entropy from Uuid::new_v4().
    let id = Uuid::new_v4().simple().to_string()[..16].to_string();
    atomic_write_private(&path, format!("{id}\n").as_bytes())?;
    Ok(id)
}

/// Deterministic OpenRouter key name scoped to this worker installation.
pub fn format_key_name(install_id: &str, run_id: Uuid, attempt: u32) -> String {
    let run8 = &run_id.simple().to_string()[..8];
    format!("sf-run-{install_id}-{run8}-{attempt}")
}

/// Exact prefix owned by this worker installation for orphan key reconciliation.
pub fn install_key_prefix(install_id: &str) -> String {
    format!("sf-run-{install_id}-")
}

/// Worker-local budget policy stored in `config_dir()/budget-policy.json`.
/// Server cannot override these ceilings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetPolicy {
    pub enabled: bool,
    pub max_budget_usd: f64,
    pub max_daily_spend_usd: f64,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            max_budget_usd: DEFAULT_MAX_BUDGET_USD,
            max_daily_spend_usd: DEFAULT_MAX_DAILY_SPEND_USD,
        }
    }
}

impl BudgetPolicy {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = policy_path(dir);
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let policy: Self = serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;
        Ok(policy)
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        if self.max_budget_usd <= 0.0 || !self.max_budget_usd.is_finite() {
            bail!("max_budget_usd must be positive");
        }
        if self.max_daily_spend_usd <= 0.0 || !self.max_daily_spend_usd.is_finite() {
            bail!("max_daily_spend_usd must be positive");
        }
        let json = serde_json::to_vec_pretty(self)?;
        atomic_write_private(&policy_path(dir), &json)
    }
}

/// Exclusive lockfile guard for `budget-ledger.json` and `openrouter-keys.json`.
struct FileLock {
    _file: fs::File,
}

impl FileLock {
    fn acquire(lock_path: PathBuf) -> Result<Self> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .with_context(|| format!("open lock {}", lock_path.display()))?;
        file.lock()
            .with_context(|| format!("acquire exclusive flock {}", lock_path.display()))?;
        Ok(Self { _file: file })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetReservation {
    pub budget_id: Uuid,
    pub cap_micros: i64,
    pub entry_cap_micros: i64,
    pub entry_slots_total: i32,
    pub judge_cap_micros: i64,
    pub judge_slots_total: i32,
    #[serde(default)]
    pub minted_entry_slots: i32,
    #[serde(default)]
    pub minted_judge_slots: i32,
    #[serde(default)]
    pub minted_limit_micros: i64,
    #[serde(default)]
    pub actual_billed_micros: i64,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub released: bool,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpendRecord {
    pub budget_id: Uuid,
    pub billed_micros: i64,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeySpendRecord {
    pub budget_id: Uuid,
    pub billed_micros: i64,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsettledKeyReservation {
    pub budget_id: Uuid,
    pub limit_micros: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BudgetLedgerData {
    #[serde(default)]
    pub reservations: HashMap<Uuid, BudgetReservation>,
    /// Legacy finalized spend entries (for budgets with server-reported spend when no key_spends exist).
    #[serde(default)]
    pub daily_spends: Vec<SpendRecord>,
    /// Authoritative per-key billed spends keyed by OpenRouter key hash.
    /// Kept independently of reservations so mid-run cancels NEVER bypass the rolling 24h limit.
    #[serde(default)]
    pub key_spends: HashMap<String, KeySpendRecord>,
    /// Live/unsettled minted keys keyed by key_name. Keeps each unsettled key's limit reserved
    /// against the rolling 24h ceiling even if its parent budget is released/cancelled mid-run.
    #[serde(default)]
    pub unsettled_keys: HashMap<String, UnsettledKeyReservation>,
}

impl BudgetLedgerData {
    /// Remove expired **unconfirmed** reservations and prune spend records older than 24 hours.
    fn prune(&mut self, now: DateTime<Utc>) {
        let cutoff = now - chrono::Duration::hours(24);
        self.daily_spends.retain(|s| s.recorded_at >= cutoff);
        self.key_spends.retain(|_, s| s.recorded_at >= cutoff);
        self.unsettled_keys.retain(|_, u| u.created_at >= cutoff);
        self.reservations.retain(|_, r| {
            if r.released {
                return false;
            }
            // Confirmed budgets NEVER expire locally while queued runs wait.
            r.confirmed || r.expires_at > now
        });
    }

    fn key_spend_for_budget(&self, budget_id: Uuid, cutoff: DateTime<Utc>) -> i64 {
        self.key_spends
            .values()
            .filter(|s| s.budget_id == budget_id && s.recorded_at >= cutoff)
            .map(|s| s.billed_micros)
            .sum()
    }

    pub fn rolling_24h_spend_micros(&self, now: DateTime<Utc>) -> i64 {
        let cutoff = now - chrono::Duration::hours(24);
        let key_total: i64 = self
            .key_spends
            .values()
            .filter(|s| s.recorded_at >= cutoff)
            .map(|s| s.billed_micros)
            .sum();
        let legacy_extra: i64 = self
            .daily_spends
            .iter()
            .filter(|s| s.recorded_at >= cutoff)
            .map(|s| {
                let recorded_by_key = self.key_spend_for_budget(s.budget_id, cutoff);
                s.billed_micros.saturating_sub(recorded_by_key)
            })
            .sum();
        key_total.saturating_add(legacy_extra)
    }

    /// Remaining unspent ceiling of active reservations plus any unsettled live keys whose
    /// parent budget was already released/cancelled mid-run (avoids double-counting key_spends).
    pub fn active_reservations_micros(&self) -> i64 {
        let cutoff = Utc::now() - chrono::Duration::hours(24);
        let budget_res: i64 = self
            .reservations
            .values()
            .filter(|r| !r.released)
            .map(|r| {
                let already_spent = self.key_spend_for_budget(r.budget_id, cutoff);
                r.cap_micros.saturating_sub(already_spent)
            })
            .sum();
        let unsettled_res: i64 = self
            .unsettled_keys
            .values()
            .filter(|u| !self.reservations.get(&u.budget_id).is_some_and(|r| !r.released))
            .map(|u| u.limit_micros)
            .sum();
        budget_res.saturating_add(unsettled_res)
    }
}

/// Atomic worker-local budget ledger backed by `config_dir/budget-ledger.json`.
#[derive(Debug, Clone)]
pub struct BudgetLedger {
    dir: PathBuf,
}

impl BudgetLedger {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn with_lock<T>(&self, f: impl FnOnce(&mut BudgetLedgerData, &BudgetPolicy) -> Result<T>) -> Result<T> {
        let _lock = FileLock::acquire(self.dir.join("budget-ledger.lock"))?;
        let policy = BudgetPolicy::load(&self.dir)?;
        let path = ledger_path(&self.dir);
        let mut data = if path.exists() {
            let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?
        } else {
            BudgetLedgerData::default()
        };
        let now = Utc::now();
        data.prune(now);
        let res = f(&mut data, &policy)?;
        let json = serde_json::to_vec_pretty(&data)?;
        atomic_write_private(&path, &json)?;
        Ok(res)
    }

    /// Snapshot current rolling 24h spend and active reservations (for `sidefleet budget status`).
    pub fn snapshot(&self) -> Result<(i64, i64, usize)> {
        self.with_lock(|data, _| {
            let now = Utc::now();
            Ok((
                data.rolling_24h_spend_micros(now),
                data.active_reservations_micros(),
                data.reservations.values().filter(|r| !r.released).count(),
            ))
        })
    }

    /// Prepare and atomically reserve the full budget cap in `budget-ledger.json`.
    /// Idempotent on repeat Prepare for the same `budget_id` (never double-counts or resets minted slots).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_and_reserve(
        &self,
        budget_id: Uuid,
        cap_micros: i64,
        entry_cap_micros: i64,
        entry_slots_total: i32,
        judge_cap_micros: i64,
        judge_slots_total: i32,
        expires_at: DateTime<Utc>,
    ) -> Result<()> {
        self.with_lock(|data, policy| {
            if !policy.enabled {
                bail!("worker budget policy is disabled (run `sidefleet budget enable`)");
            }
            if cap_micros <= 0 || entry_cap_micros <= 0 || entry_slots_total <= 0 {
                bail!("invalid budget cap or slot counts");
            }
            let total_slots_cap = entry_cap_micros
                .saturating_mul(entry_slots_total as i64)
                .saturating_add(judge_cap_micros.saturating_mul(judge_slots_total as i64));
            if total_slots_cap > cap_micros {
                bail!("slot caps exceed budget cap");
            }
            let max_budget_micros = usd_to_micros(policy.max_budget_usd);
            if cap_micros > max_budget_micros {
                bail!(
                    "budget cap ${:.2} exceeds worker max_budget_usd ${:.2}",
                    micros_to_usd(cap_micros),
                    policy.max_budget_usd
                );
            }

            // Idempotent repeat Prepare (e.g. /recheck or 60s lease retry):
            // keep existing reservation and minted counters intact.
            if let Some(existing) = data.reservations.get_mut(&budget_id) {
                if existing.cap_micros != cap_micros
                    || existing.entry_cap_micros != entry_cap_micros
                    || existing.entry_slots_total != entry_slots_total
                    || existing.judge_cap_micros != judge_cap_micros
                    || existing.judge_slots_total != judge_slots_total
                {
                    bail!("budget {budget_id} already reserved with different terms");
                }
                existing.expires_at = expires_at;
                return Ok(());
            }

            let now = Utc::now();
            let rolling = data.rolling_24h_spend_micros(now);
            let active = data.active_reservations_micros();
            let max_daily_micros = usd_to_micros(policy.max_daily_spend_usd);
            if rolling + active + cap_micros > max_daily_micros {
                bail!(
                    "budget cap ${:.2} exceeds worker rolling 24h ceiling ${:.2} (spent ${:.2}, reserved ${:.2})",
                    micros_to_usd(cap_micros),
                    policy.max_daily_spend_usd,
                    micros_to_usd(rolling),
                    micros_to_usd(active),
                );
            }

            data.reservations.insert(
                budget_id,
                BudgetReservation {
                    budget_id,
                    cap_micros,
                    entry_cap_micros,
                    entry_slots_total,
                    judge_cap_micros,
                    judge_slots_total,
                    minted_entry_slots: 0,
                    minted_judge_slots: 0,
                    minted_limit_micros: 0,
                    actual_billed_micros: 0,
                    confirmed: false,
                    released: false,
                    expires_at,
                    created_at: now,
                },
            );
            Ok(())
        })
    }

    /// Mark a prepared budget as confirmed so local pre-ready expiry never drops it.
    /// If the unconfirmed reservation was pruned while this worker was offline, atomically
    /// re-reserves it under the same policy ceilings (returning Err if daily limit would be exceeded).
    pub fn mark_confirmed(
        &self,
        budget_id: Uuid,
        cap_micros: i64,
        entry_cap_micros: i64,
        entry_slots_total: i32,
        judge_cap_micros: i64,
        judge_slots_total: i32,
    ) -> Result<()> {
        self.with_lock(|data, policy| {
            if let Some(res) = data.reservations.get_mut(&budget_id) {
                res.confirmed = true;
                return Ok(());
            }
            if !policy.enabled {
                bail!("worker budget policy is disabled");
            }
            let max_per_run = usd_to_micros(policy.max_budget_usd);
            let max_daily = usd_to_micros(policy.max_daily_spend_usd);
            if cap_micros <= 0 || cap_micros > max_per_run {
                bail!(
                    "budget cap ${:.2} exceeds worker per-run ceiling ${:.2}",
                    micros_to_usd(cap_micros),
                    policy.max_budget_usd
                );
            }
            let now = Utc::now();
            let used = data.rolling_24h_spend_micros(now) + data.active_reservations_micros();
            if used.saturating_add(cap_micros) > max_daily {
                bail!(
                    "late confirmation for budget {budget_id} would exceed worker 24h daily limit ${:.2}",
                    policy.max_daily_spend_usd
                );
            }
            data.reservations.insert(
                budget_id,
                BudgetReservation {
                    budget_id,
                    cap_micros,
                    entry_cap_micros,
                    entry_slots_total,
                    judge_cap_micros,
                    judge_slots_total,
                    minted_entry_slots: 0,
                    minted_judge_slots: 0,
                    minted_limit_micros: 0,
                    actual_billed_micros: 0,
                    confirmed: true,
                    released: false,
                    expires_at: now + chrono::Duration::hours(24),
                    created_at: now,
                },
            );
            Ok(())
        })
    }

    /// Pre-mint atomic gate (R1): called under the SAME ledger lock before every OpenRouter key mint.
    /// Refuses unless policy is enabled, budget is reserved, cap matches a prepared slot within
    /// slot counts, cumulative minted limits stay within cap, and daily ceiling still holds.
    pub fn authorize_mint(&self, budget_id: Uuid, run_cap_micros: i64, is_judge: bool) -> Result<()> {
        self.authorize_mint_key(budget_id, run_cap_micros, is_judge, None)
    }

    pub fn authorize_mint_key(
        &self,
        budget_id: Uuid,
        run_cap_micros: i64,
        is_judge: bool,
        key_name: Option<&str>,
    ) -> Result<()> {
        self.with_lock(|data, policy| {
            if !policy.enabled {
                bail!("worker budget policy is disabled");
            }
            let now = Utc::now();
            let rolling = data.rolling_24h_spend_micros(now);
            let active = data.active_reservations_micros();
            let max_daily_micros = usd_to_micros(policy.max_daily_spend_usd);
            if rolling + active > max_daily_micros {
                bail!(
                    "worker rolling 24h ceiling ${:.2} exceeded",
                    policy.max_daily_spend_usd
                );
            }

            let Some(res) = data.reservations.get_mut(&budget_id) else {
                bail!("budget {budget_id} has no active local reservation on this worker");
            };
            if res.released {
                bail!("budget {budget_id} reservation was already released");
            }
            if run_cap_micros <= 0 {
                bail!("invalid run cap");
            }

            // A claimed run proves the server confirmed the budget.
            res.confirmed = true;

            if is_judge {
                if res.judge_slots_total <= 0 || run_cap_micros != res.judge_cap_micros {
                    bail!(
                        "judge cap ${:.4} does not match prepared judge_cap ${:.4}",
                        micros_to_usd(run_cap_micros),
                        micros_to_usd(res.judge_cap_micros)
                    );
                }
                if res.minted_judge_slots >= res.judge_slots_total {
                    bail!(
                        "budget {budget_id} judge slots exhausted ({}/{})",
                        res.minted_judge_slots,
                        res.judge_slots_total
                    );
                }
            } else {
                if run_cap_micros != res.entry_cap_micros {
                    bail!(
                        "entry cap ${:.4} does not match prepared entry_cap ${:.4}",
                        micros_to_usd(run_cap_micros),
                        micros_to_usd(res.entry_cap_micros)
                    );
                }
                if res.minted_entry_slots >= res.entry_slots_total {
                    bail!(
                        "budget {budget_id} entry slots exhausted ({}/{})",
                        res.minted_entry_slots,
                        res.entry_slots_total
                    );
                }
            }

            if res.minted_limit_micros.saturating_add(run_cap_micros) > res.cap_micros {
                bail!(
                    "minting ${:.4} would exceed budget {budget_id} cap ${:.2}",
                    micros_to_usd(run_cap_micros),
                    micros_to_usd(res.cap_micros)
                );
            }

            if is_judge {
                res.minted_judge_slots += 1;
            } else {
                res.minted_entry_slots += 1;
            }
            res.minted_limit_micros += run_cap_micros;
            if let Some(kn) = key_name {
                data.unsettled_keys.insert(
                    kn.to_string(),
                    UnsettledKeyReservation {
                        budget_id,
                        limit_micros: run_cap_micros,
                        created_at: now,
                    },
                );
            }
            Ok(())
        })
    }

    /// Remove an unsettled key reservation (e.g. if OpenRouter key mint failed or key settled with $0).
    pub fn settle_unsettled_key(&self, key_name: &str) -> Result<()> {
        self.with_lock(|data, _| {
            data.unsettled_keys.remove(key_name);
            Ok(())
        })
    }

    /// Record billed spend for a key (idempotent by key_hash).
    /// Always records in key_spends even if the budget was already released/cancelled mid-run,
    /// so repeated cancels can never bypass the rolling 24h daily limit.
    pub fn record_billed_spend(&self, budget_id: Uuid, key_hash: &str, billed_micros: i64) -> Result<()> {
        self.record_billed_spend_for_key(budget_id, None, key_hash, billed_micros)
    }

    /// Atomically settle an unsettled key reservation and record its billed spend.
    pub fn record_billed_spend_for_key(
        &self,
        budget_id: Uuid,
        key_name: Option<&str>,
        key_hash: &str,
        billed_micros: i64,
    ) -> Result<()> {
        self.with_lock(|data, _| {
            if let Some(kn) = key_name {
                data.unsettled_keys.remove(kn);
            }
            if billed_micros <= 0 {
                return Ok(());
            }
            let now = Utc::now();
            let prev = data
                .key_spends
                .get(key_hash)
                .map(|k| k.billed_micros)
                .unwrap_or(0);
            let next = prev.max(billed_micros);
            data.key_spends.insert(
                key_hash.to_string(),
                KeySpendRecord {
                    budget_id,
                    billed_micros: next,
                    recorded_at: now,
                },
            );
            if let Some(res) = data.reservations.get_mut(&budget_id) {
                res.actual_billed_micros = res.actual_billed_micros.saturating_add(next.saturating_sub(prev));
            }
            Ok(())
        })
    }

    /// Release unused reservation when a budget reaches a terminal state.
    /// Converts actual billed spend into a rolling 24h spend record (idempotently).
    pub fn release_budget(&self, budget_id: Uuid, server_spent_micros: i64) -> Result<()> {
        self.with_lock(|data, _| {
            let now = Utc::now();
            if let Some(res) = data.reservations.remove(&budget_id) {
                let final_spend = res.actual_billed_micros.max(server_spent_micros).max(0);
                if final_spend > 0 && !data.daily_spends.iter().any(|s| s.budget_id == budget_id) {
                    data.daily_spends.push(SpendRecord {
                        budget_id,
                        billed_micros: final_spend,
                        recorded_at: now,
                    });
                }
            }
            Ok(())
        })
    }
}

/// State of an OpenRouter scoped key in `config_dir()/openrouter-keys.json`.
/// NEVER stores the secret key string — only hash, name, expiry, and lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyLedgerState {
    Minting,
    Active,
    Revoking,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyLedgerEntry {
    pub run_id: Uuid,
    pub budget_id: Uuid,
    pub key_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_hash: Option<String>,
    pub limit_micros: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    pub state: KeyLedgerState,
    #[serde(default)]
    pub billed_micros: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_micros: Option<i64>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub spend_reported: bool,
    pub updated_at: DateTime<Utc>,
}

/// Durable local key ledger (`config_dir/openrouter-keys.json`) for pre-mint WAL and revoke retries.
#[derive(Debug, Clone)]
pub struct KeyLedger {
    dir: PathBuf,
}

impl KeyLedger {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn with_lock<T>(&self, f: impl FnOnce(&mut Vec<KeyLedgerEntry>) -> Result<T>) -> Result<T> {
        let _lock = FileLock::acquire(self.dir.join("openrouter-keys.lock"))?;
        let path = keys_ledger_path(&self.dir);
        let mut entries: Vec<KeyLedgerEntry> = if path.exists() {
            let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?
        } else {
            Vec::new()
        };
        let res = f(&mut entries)?;
        let json = serde_json::to_vec_pretty(&entries)?;
        atomic_write_private(&path, &json)?;
        Ok(res)
    }

    pub fn record_minting(&self, run_id: Uuid, budget_id: Uuid, key_name: String, limit_micros: i64) -> Result<()> {
        self.with_lock(|entries| {
            entries.push(KeyLedgerEntry {
                run_id,
                budget_id,
                key_name,
                key_hash: None,
                limit_micros,
                expires_at: None,
                state: KeyLedgerState::Minting,
                billed_micros: 0,
                usage_micros: None,
                revoked: false,
                spend_reported: false,
                updated_at: Utc::now(),
            });
            Ok(())
        })
    }

    pub fn mark_active(
        &self,
        key_name: &str,
        key_hash: String,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<()> {
        self.with_lock(|entries| {
            if let Some(e) = entries.iter_mut().find(|e| e.key_name == key_name) {
                e.key_hash = Some(key_hash);
                e.expires_at = expires_at;
                e.state = KeyLedgerState::Active;
                e.updated_at = Utc::now();
            }
            Ok(())
        })
    }

    pub fn mark_revoking(
        &self,
        key_name: &str,
        usage_micros: Option<i64>,
        revoked: bool,
        spend_reported: bool,
    ) -> Result<()> {
        self.with_lock(|entries| {
            if let Some(e) = entries.iter_mut().find(|e| e.key_name == key_name) {
                e.state = KeyLedgerState::Revoking;
                if let Some(u) = usage_micros {
                    let next = u.max(e.billed_micros);
                    e.billed_micros = next;
                    e.usage_micros = Some(next);
                }
                e.revoked = e.revoked || revoked;
                e.spend_reported = e.spend_reported || spend_reported;
                e.updated_at = Utc::now();
            }
            Ok(())
        })
    }

    pub fn remove_by_name(&self, key_name: &str) -> Result<()> {
        self.with_lock(|entries| {
            entries.retain(|e| e.key_name != key_name);
            Ok(())
        })
    }

    pub fn list(&self) -> Result<Vec<KeyLedgerEntry>> {
        self.with_lock(|entries| Ok(entries.clone()))
    }
}

/// Classification of a budgeted run failure (runs BEFORE signed_out / usage_limit checks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetFailureKind {
    KeyExpired,
    BudgetExhausted,
    Other,
}

impl BudgetFailureKind {
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::KeyExpired => Some("budget key expired"),
            Self::BudgetExhausted => Some("budget cap exhausted"),
            Self::Other => None,
        }
    }
}

/// Classify a budgeted run failure as `key_expired`, `budget_exhausted`, or `other`.
/// Must be called before `signed_out_in` and `result_usage_limit` so a revoked/expired/exhausted
/// scoped key never triggers `signin::recheck` or a 1-hour `worker_limits` ban.
pub fn classify_budget_error(
    error_text: &str,
    usage_micros: i64,
    limit_micros: i64,
    key_expired: bool,
) -> BudgetFailureKind {
    let lower = error_text.to_ascii_lowercase();
    let near_limit = limit_micros > 0 && (usage_micros as f64) >= (limit_micros as f64) * 0.98;

    // 1. Key expired while usage is below 98% of cap (or explicit expired message).
    if (key_expired && !near_limit)
        || lower.contains("key expired")
        || lower.contains("api key has expired")
        || lower.contains("key has expired")
    {
        return BudgetFailureKind::KeyExpired;
    }

    // 2. Cap exhaustion / insufficient credits.
    if near_limit
        || lower.contains("key limit exceeded")
        || lower.contains("spend limit")
        || lower.contains("insufficient credits")
        || lower.contains("payment required")
        || lower.contains("status 402")
        || lower.contains("http 402")
        || (lower.contains("403") && (lower.contains("limit") || lower.contains("credit") || lower.contains("budget")))
    {
        return BudgetFailureKind::BudgetExhausted;
    }

    BudgetFailureKind::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r1_refuses_unprepared_inflated_and_extra_slots() {
        let dir = tempfile::tempdir().unwrap();
        let policy = BudgetPolicy { enabled: true, max_budget_usd: 20.0, max_daily_spend_usd: 50.0 };
        policy.save(dir.path()).unwrap();
        let ledger = BudgetLedger::new(dir.path().to_path_buf());

        let unknown = Uuid::new_v4();
        // Unprepared budget refused.
        assert!(ledger.authorize_mint(unknown, 1_000_000, false).is_err());

        // Prepare $4.00 budget for 2 entries ($2.00 each).
        let bid = Uuid::new_v4();
        let exp = Utc::now() + chrono::Duration::hours(1);
        ledger.prepare_and_reserve(bid, 4_000_000, 2_000_000, 2, 0, 0, exp).unwrap();

        // Inflated cap ($2.50 instead of $2.00) refused.
        assert!(ledger.authorize_mint(bid, 2_500_000, false).is_err());
        // Judge slot when judge_slots_total == 0 refused.
        assert!(ledger.authorize_mint(bid, 2_000_000, true).is_err());

        // First two valid entry slots succeed.
        ledger.authorize_mint(bid, 2_000_000, false).unwrap();
        ledger.authorize_mint(bid, 2_000_000, false).unwrap();

        // Third extra slot refused!
        assert!(ledger.authorize_mint(bid, 2_000_000, false).is_err());
    }

    #[test]
    fn repeat_prepare_is_idempotent_and_confirmation_prevents_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let policy = BudgetPolicy { enabled: true, max_budget_usd: 20.0, max_daily_spend_usd: 15.0 };
        policy.save(dir.path()).unwrap();
        let ledger = BudgetLedger::new(dir.path().to_path_buf());

        let bid = Uuid::new_v4();
        let exp = Utc::now() + chrono::Duration::hours(1);
        ledger.prepare_and_reserve(bid, 10_000_000, 5_000_000, 2, 0, 0, exp).unwrap();
        // Repeat Prepare must NOT double-count ($10 + $10 > $15 daily cap would fail if not idempotent).
        ledger.prepare_and_reserve(bid, 10_000_000, 5_000_000, 2, 0, 0, exp).unwrap();

        // Confirm, then even if expires_at is in the past, reservation stays alive.
        ledger.mark_confirmed(bid, 10_000_000, 5_000_000, 2, 0, 0).unwrap();
        let past = Utc::now() - chrono::Duration::minutes(5);
        ledger.prepare_and_reserve(bid, 10_000_000, 5_000_000, 2, 0, 0, past).unwrap();
        ledger.authorize_mint(bid, 5_000_000, false).unwrap();

        // Release converts actual billed spend ($1.25) to rolling 24h spend and frees unused $8.75.
        ledger.record_billed_spend(bid, "kh-test", 1_250_000).unwrap();
        ledger.release_budget(bid, 1_250_000).unwrap();
        let (rolling, active, count) = ledger.snapshot().unwrap();
        assert_eq!(rolling, 1_250_000);
        assert_eq!(active, 0);
        assert_eq!(count, 0);
    }

    #[test]
    fn r3_install_ids_are_distinct_random_64bit_hex() {
        let d1 = tempfile::tempdir().unwrap();
        let d2 = tempfile::tempdir().unwrap();
        let id1 = load_or_create_install_id(d1.path()).unwrap();
        let id2 = load_or_create_install_id(d2.path()).unwrap();
        assert_eq!(id1.len(), 16);
        assert_eq!(id2.len(), 16);
        assert_ne!(id1, id2);
        // Persisted across reloads.
        assert_eq!(load_or_create_install_id(d1.path()).unwrap(), id1);
    }

    #[test]
    fn classifies_key_expired_vs_budget_exhausted() {
        // Expired with low usage -> KeyExpired.
        assert_eq!(
            classify_budget_error("HTTP 401 unauthorized", 100_000, 2_000_000, true),
            BudgetFailureKind::KeyExpired
        );
        // Explicit expired error -> KeyExpired.
        assert_eq!(
            classify_budget_error("OpenRouter API key has expired", 0, 2_000_000, false),
            BudgetFailureKind::KeyExpired
        );
        // Usage >= 98% of cap -> BudgetExhausted even if expired flag set.
        assert_eq!(
            classify_budget_error("failed", 1_970_000, 2_000_000, true),
            BudgetFailureKind::BudgetExhausted
        );
        // 402 / key limit exceeded -> BudgetExhausted.
        assert_eq!(
            classify_budget_error("HTTP 402 Key limit exceeded", 500_000, 2_000_000, false),
            BudgetFailureKind::BudgetExhausted
        );
        // Unrelated network error -> Other.
        assert_eq!(
            classify_budget_error("connection reset by peer", 100_000, 2_000_000, false),
            BudgetFailureKind::Other
        );
    }

    #[test]
    fn release_while_key_is_live_keeps_limit_reserved_until_settled() {
        let dir = std::env::temp_dir().join(format!("sf-budget-live-{}", Uuid::new_v4()));
        let policy = BudgetPolicy {
            enabled: true,
            max_budget_usd: 50.0,
            max_daily_spend_usd: 50.0,
        };
        policy.save(&dir).unwrap();
        let ledger = BudgetLedger::new(dir.clone());
        let b1 = Uuid::new_v4();
        let exp = Utc::now() + chrono::Duration::minutes(15);
        ledger.prepare_and_reserve(b1, 20_000_000, 20_000_000, 1, 0, 0, exp).unwrap();
        ledger.mark_confirmed(b1, 20_000_000, 20_000_000, 1, 0, 0).unwrap();
        ledger.authorize_mint_key(b1, 20_000_000, false, Some("sf-run-live-1")).unwrap();

        // Budget cancelled mid-run before agent stops: Release arrives while key is still unsettled.
        ledger.release_budget(b1, 0).unwrap();

        // Attempting to reserve a full $50 budget MUST fail while the $20 key is still live.
        let b2 = Uuid::new_v4();
        assert!(ledger.prepare_and_reserve(b2, 50_000_000, 50_000_000, 1, 0, 0, exp).is_err());
        // Up to $30 succeeds.
        assert!(ledger.prepare_and_reserve(b2, 30_000_000, 30_000_000, 1, 0, 0, exp).is_ok());

        // Once the live key settles with $5 actual spend, $15 of headroom frees up (leaving $50 - $30 - $5 = $15).
        ledger.record_billed_spend_for_key(b1, Some("sf-run-live-1"), "kh-live-1", 5_000_000).unwrap();
        let b3 = Uuid::new_v4();
        assert!(ledger.prepare_and_reserve(b3, 15_000_000, 15_000_000, 1, 0, 0, exp).is_ok());
        let b4 = Uuid::new_v4();
        assert!(ledger.prepare_and_reserve(b4, 1_000_000, 1_000_000, 1, 0, 0, exp).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mid_run_cancel_still_counts_spend_against_daily_limit() {
        let dir = tempfile::tempdir().unwrap();
        let policy = BudgetPolicy { enabled: true, max_budget_usd: 25.0, max_daily_spend_usd: 15.0 };
        policy.save(dir.path()).unwrap();
        let ledger = BudgetLedger::new(dir.path().to_path_buf());
        let b1 = Uuid::new_v4();
        ledger.prepare_and_reserve(b1, 10_000_000, 5_000_000, 2, 0, 0, Utc::now() + chrono::Duration::minutes(10)).unwrap();
        ledger.mark_confirmed(b1, 10_000_000, 5_000_000, 2, 0, 0).unwrap();
        // Cancel arrives while run is still stopping -> releases reservation.
        ledger.release_budget(b1, 0).unwrap();
        // Late billed spend arrives after cancel -> MUST still count toward rolling 24h limit!
        ledger.record_billed_spend(b1, "kh-cancel-1", 10_000_000).unwrap();
        // A new $6 budget would push 24h spend to $16 > $15 daily limit -> MUST fail!
        let b2 = Uuid::new_v4();
        assert!(ledger.prepare_and_reserve(b2, 6_000_000, 3_000_000, 2, 0, 0, Utc::now() + chrono::Duration::minutes(10)).is_err());
        // A $5 budget fits ($10 + $5 = $15 <= $15) -> succeeds.
        assert!(ledger.prepare_and_reserve(b2, 5_000_000, 2_500_000, 2, 0, 0, Utc::now() + chrono::Duration::minutes(10)).is_ok());
    }

    #[test]
    fn late_confirmation_after_offline_expiry_re_reserves_safely() {
        let dir = tempfile::tempdir().unwrap();
        let policy = BudgetPolicy { enabled: true, max_budget_usd: 25.0, max_daily_spend_usd: 20.0 };
        policy.save(dir.path()).unwrap();
        let ledger = BudgetLedger::new(dir.path().to_path_buf());
        let b1 = Uuid::new_v4();
        // Prepare with already-expired timestamp (simulates worker offline past expires_at).
        ledger.prepare_and_reserve(b1, 10_000_000, 5_000_000, 2, 0, 0, Utc::now() - chrono::Duration::minutes(1)).unwrap();
        // Late Confirm re-reserves atomically so subsequent authorize_mint succeeds!
        ledger.mark_confirmed(b1, 10_000_000, 5_000_000, 2, 0, 0).unwrap();
        assert!(ledger.authorize_mint(b1, 5_000_000, false).is_ok());
    }
}
