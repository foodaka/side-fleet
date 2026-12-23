//! The worker loop: register, heartbeat every 15s, long-poll for a claimable run,
//! execute it, and report back. Backs off on control plane errors.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sidefleet_core::{Agent, Capabilities, NewEvent, PrCheck, PrReport, Run, RunControl, RunStatus, Slots, WorktreeCleanupRequest, WorktreeCleanupResult, ASK_MODE, LIVE_TEXT};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use anyhow::{Context, Result};
use serde_json::json;
use tokio::sync::{mpsc, watch, Mutex, OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use crate::agent::{self, AgentSpec, ApprovalHook};
use crate::approval::{self, Bridge};
use crate::checkpoint::{self, ChangeTracker};
use crate::cleanup::{self, ActiveRuns};
use crate::client::{Backoff, Claimed, ClientError, ControlClient, Rejected};
use crate::diff;
use crate::handoff;
use crate::setup;
use crate::signin;
use crate::snapshot;
use crate::detect::{self, DetectOptions};

/// How long the control plane may hold a claim open waiting for a run.
/// How often to look again for agents that were not installed at start-up.
const AGENT_RECHECK: Duration = Duration::from_secs(300);
const CLAIM_WAIT: Duration = Duration::from_secs(25);
/// How long a run the control plane already ended gets to stop before it is cut off.
const END_GRACE: Duration = Duration::from_secs(20);

/// A run this worker is executing, by id.
type RunningMap = Arc<std::sync::Mutex<HashMap<Uuid, Running>>>;

struct Running {
    /// Stops the agent, as the Stop button does.
    stop: watch::Sender<bool>,
    task: tokio::task::AbortHandle,
    /// `end_finished_run` is already on it.
    ending: bool,
}

/// A run's slot here, freed when its task ends: normally, or cut off.
struct Slot {
    id: Uuid,
    active_count: Arc<AtomicUsize>,
    done_tx: mpsc::UnboundedSender<Uuid>,
    running: RunningMap,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.active_count.fetch_sub(1, Ordering::Relaxed);
        self.running.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
        let _ = self.done_tx.send(self.id);
    }
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The control plane already ended run `id` (stopped on the page while it was stuck
/// here): stop it, and cut it off if it hasn't ended after `grace`, so its slot frees.
fn end_finished_run(running: &RunningMap, id: Uuid, grace: Duration) {
    let stop = {
        let mut map = running.lock().unwrap_or_else(|e| e.into_inner());
        match map.get_mut(&id) {
            Some(r) if !r.ending => {
                r.ending = true;
                r.stop.clone()
            }
            _ => return,
        }
    };
    tracing::warn!(run_id = %id, "the control plane already ended this run; stopping it here");
    let _ = stop.send(true);
    let running = running.clone();
    tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        let task = running.lock().unwrap_or_else(|e| e.into_inner()).get(&id).map(|r| r.task.clone());
        if let Some(task) = task {
            tracing::warn!(run_id = %id, "run did not stop; cutting it off to free its slot");
            task.abort();
        }
    });
}

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub control_url: String,
    pub token: String,
    pub worker_id: String,
    pub display_name: String,
    pub repos_root: PathBuf,
    pub claude_bin: String,
    pub codex_bin: String,
    pub opencode_bin: String,
    /// Antigravity's CLI, `agy`.
    pub antigravity_bin: String,
    pub permission_mode: String,
    pub max_turns: Option<u32>,
    pub extra_args: Vec<String>,
    pub poll_interval: Duration,
    pub heartbeat_interval: Duration,
    pub check_sign_in: bool,
    pub scan_depth: usize,
    /// Only used by tests: exit after this many runs.
    pub max_runs: Option<usize>,
    /// How many runs may execute at the same time on this machine.
    pub parallel: usize,
    /// Where per-task git worktrees are created (`<dir>/<repo-slug>/<root run id>`).
    pub worktrees_dir: PathBuf,
    /// Build of this binary, reported in capabilities.
    pub version: String,
    /// Act on "Update" from the page: pull/reinstall and restart when idle.
    pub allow_remote_update: bool,
    /// The `sidefleet` executable, which serves "Ask me" permission prompts to Claude
    /// Code (`sidefleet approval-mcp`). None: "Ask me" refuses like "Read & edit files".
    pub approval_exe: Option<PathBuf>,
    /// How long a tool call waits for someone to approve it before it is denied.
    pub approval_timeout: Duration,
}

impl WorkerConfig {
    pub fn bins(&self) -> signin::Bins<'_> {
        signin::Bins { claude: &self.claude_bin, codex: &self.codex_bin, opencode: &self.opencode_bin, antigravity: &self.antigravity_bin }
    }
}

pub async fn run(cfg: WorkerConfig) -> Result<()> {
    let client = ControlClient::new(&cfg.control_url, &cfg.token, &cfg.worker_id)?;
    let detect_opts = DetectOptions {
        claude_bin: cfg.claude_bin.clone(),
        codex_bin: cfg.codex_bin.clone(),
        opencode_bin: cfg.opencode_bin.clone(),
        antigravity_bin: cfg.antigravity_bin.clone(),
        repos_root: cfg.repos_root.clone(),
        check_sign_in: cfg.check_sign_in,
        scan_depth: cfg.scan_depth,
    };

    tracing::info!(worker = %cfg.worker_id, repos_root = %cfg.repos_root.display(), "detecting capabilities");
    let mut caps = detect::detect_all(&detect_opts).await;
    caps.slots = Some(Slots { parallel: cfg.parallel.max(1), active: 0 });
    caps.can_sign_in = true;
    // An agent whose start-up sign-in check failed on an expired sign-in takes no tasks.
    if let Some(c) = &caps.agents.claude {
        if let Some(msg) = c.sign_in_error.as_deref().and_then(|e| sidefleet_core::auth_failure(Agent::Claude, e)) {
            signin::mark(&mut caps, Agent::Claude, &msg);
        }
    }
    if caps.agents.codex.as_ref().is_some_and(|c| c.signed_in == Some(false)) {
        signin::mark(&mut caps, Agent::Codex, "Not logged in");
    }
    caps.version = cfg.version.clone();
    // Load worker-local budget policy, management key (NEVER from env), and install ID.
    let budget_dir = crate::budget::config_dir();
    let install_id = crate::budget::load_or_create_install_id(&budget_dir).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "failed to load worker install id");
        Uuid::new_v4().simple().to_string()[..16].to_string()
    });
    let budget_ledger = crate::budget::BudgetLedger::new(budget_dir.clone());
    let key_ledger = crate::budget::KeyLedger::new(budget_dir.clone());
    let or_client = crate::openrouter::OpenRouterClient::default_client().ok();
    let budget_enabled = refresh_openrouter_budget_capability(&mut caps, &budget_dir, or_client.as_ref()).await;

    // Startup orphan reaper (R3): revokes ONLY keys matching this install's exact sf-run-<install_id>-* prefix,
    // records billed spend into local rolling 24h ledger, and flushes any unreported spends to the server.
    // Runs whenever a management key is present (even after `sidefleet budget disable`) so leftover keys are never stranded.
    let _ = budget_enabled;
    if let (Some(or_c), Ok(Some(mgmt))) = (or_client.as_ref(), crate::budget::load_management_key(&budget_dir)) {
        match crate::openrouter::reap_orphan_keys(or_c, &mgmt, &install_id, &key_ledger, &std::collections::HashSet::new()).await {
            Ok(reaped) if !reaped.is_empty() => {
                tracing::info!(count = reaped.len(), install_id = %install_id, "reaped orphan OpenRouter keys on startup");
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "startup OpenRouter orphan key sweep failed"),
        }
        flush_unsettled_budget_keys(
            or_c,
            &mgmt,
            &budget_ledger,
            &key_ledger,
            &client,
            &cfg.worker_id,
            &std::collections::HashSet::new(),
        )
        .await;
    }

    log_caps(&caps);
    let caps = Arc::new(Mutex::new(caps));
    let active_count = Arc::new(AtomicUsize::new(0));
    // Active runs: run id -> (repo, isolation, thread root). Reported on every heartbeat so the
    // control plane can fail runs we no longer execute; also keeps in-place runs one per repo.
    let active: ActiveRuns = Arc::new(Mutex::new(HashMap::new()));
    let running: RunningMap = Arc::default();
    // Wakes a claim held while every agent was signed out, when a recheck finds one signed in.
    let signed_in_again = Arc::new(tokio::sync::Notify::new());

    register_with_backoff(&client, &cfg, &caps, &active).await;
    // What the control plane takes, before the first run posts anything (the heartbeat
    // task's first beat is an interval away).
    match client.heartbeat(&caps.lock().await.clone(), &[]).await {
        Ok(resp) => client.set_gzip(resp.accepts_gzip),
        Err(e) => tracing::debug!(error = %e, "first heartbeat failed"),
    }

    // Heartbeat task: re-scans repos each time so new checkouts show up.
    {
        let client = client.clone();
        let caps = caps.clone();
        let interval = cfg.heartbeat_interval;
        let root = cfg.repos_root.clone();
        let depth = cfg.scan_depth;
        let cfg2 = cfg.clone();
        let detect_opts = detect_opts.clone();
        let parallel = cfg.parallel.max(1);
        let active_count = active_count.clone();
        let active = active.clone();
        let running = running.clone();
        let signed_in_again = signed_in_again.clone();
        // A worktree cleanup in progress, and its report until the control plane has it.
        let cleaning = Arc::new(AtomicBool::new(false));
        let cleaned = Arc::new(Mutex::new(None));
        let hb_budget_dir = budget_dir.clone();
        let hb_budget_ledger = budget_ledger.clone();
        let hb_key_ledger = key_ledger.clone();
        let hb_or_client = or_client.clone();
        let hb_flushing_keys = Arc::new(AtomicBool::new(false));
        tokio::spawn(async move {
            let mut agents_checked = Instant::now();
            let mut sign_ins_checked = Instant::now();
            // Claude Code's commands as the control plane has them (register sent them): a long
            // list that changes rarely, so heartbeats leave it out until it does.
            let mut sent_commands = claude_commands(&*caps.lock().await);
            loop {
                tokio::time::sleep(interval).await;
                // A signed-out agent: ask its CLI, cheaply, whether it is signed in again.
                if sign_ins_checked.elapsed() >= signin::recheck_every() && !caps.lock().await.signed_out.is_empty() {
                    sign_ins_checked = Instant::now();
                    let bins = signin::Bins {
                        claude: &detect_opts.claude_bin,
                        codex: &detect_opts.codex_bin,
                        opencode: &detect_opts.opencode_bin,
                        antigravity: &detect_opts.antigravity_bin,
                    };
                    if signin::recheck(&caps, bins).await {
                        signed_in_again.notify_waiters();
                    }
                }
                // Agents installed after start-up show up without a restart.
                if agents_checked.elapsed() >= AGENT_RECHECK {
                    agents_checked = Instant::now();
                    let current = caps.lock().await.agents.clone();
                    if let Some(agents) = detect::detect_missing(&current, &detect_opts).await {
                        let mut c = caps.lock().await;
                        c.agents = agents;
                        tracing::info!("found a newly installed agent");
                        log_caps(&c);
                    }
                    if let Some(claude) = current.claude.as_ref() {
                        if let Some(updated) = detect::claude_updated(claude, &detect_opts.claude_bin).await {
                            let mut c = caps.lock().await;
                            c.agents.claude = Some(updated);
                            log_caps(&c);
                        }
                    }
                }
                // Scan repos and system stats before locking `caps`, so a concurrent `claim`
                // never blocks waiting for a filesystem walk.
                let repos = detect::scan_repos(&root, depth);
                let system = detect::system_stats(&root);
                let slots = Slots { parallel, active: active_count.load(Ordering::Relaxed) };
                let mut snapshot = {
                    let mut c = caps.lock().await;
                    c.repos = repos;
                    c.system = Some(system);
                    c.slots = Some(slots);
                    c.clone()
                };
                let commands = claude_commands(&snapshot);
                if commands == sent_commands {
                    if let Some(c) = snapshot.agents.claude.as_mut() {
                        c.commands.clear();
                    }
                }
                let ids: Vec<Uuid> = active.lock().await.keys().copied().collect();
                // Periodically retry failed usage reads, revocations, and spend reports for non-active runs
                // in a detached task so OpenRouter latency can NEVER delay worker heartbeats.
                if let Some(or_c) = hb_or_client.as_ref() {
                    let has_pending = hb_key_ledger.list().map(|v| !v.is_empty()).unwrap_or(false);
                    if has_pending
                        && hb_flushing_keys
                            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                            .is_ok()
                    {
                        let or_c = or_c.clone();
                        let dir = hb_budget_dir.clone();
                        let b_ledger = hb_budget_ledger.clone();
                        let k_ledger = hb_key_ledger.clone();
                        let cli = client.clone();
                        let wid = cfg2.worker_id.clone();
                        let active_set: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
                        let guard = hb_flushing_keys.clone();
                        tokio::spawn(async move {
                            if let Ok(Some(mgmt)) = crate::budget::load_management_key(&dir) {
                                flush_unsettled_budget_keys(
                                    &or_c,
                                    &mgmt,
                                    &b_ledger,
                                    &k_ledger,
                                    &cli,
                                    &wid,
                                    &active_set,
                                )
                                .await;
                            }
                            guard.store(false, Ordering::SeqCst);
                        });
                    }
                }
                // Ahead of the heartbeat, so its answer can't still ask for the cleanup reported here.
                let report = cleaned.lock().await.take();
                if let Some(report) = report {
                    match client.worktree_cleanup_done(&report).await {
                        Ok(()) => cleaning.store(false, Ordering::SeqCst),
                        Err(e) => {
                            tracing::warn!(error = %e, "reporting the worktree cleanup failed; trying again");
                            *cleaned.lock().await = Some(report);
                        }
                    }
                }
                match client.heartbeat(&snapshot, &ids).await {
                    Ok(resp) => {
                        sent_commands = commands;
                        client.set_gzip(resp.accepts_gzip);
                        for id in resp.finished_runs {
                            end_finished_run(&running, id, END_GRACE);
                        }
                        if !resp.check_prs.is_empty() {
                            tokio::spawn(check_prs(client.clone(), cfg2.repos_root.clone(), resp.check_prs));
                        }
                        if resp.list_pull_requests {
                            let (client, repos) = (client.clone(), snapshot.repos.clone());
                            tokio::spawn(async move {
                                let (prs, error) = crate::pr::authored(&repos).await;
                                if let Err(e) = client.report_authored_prs(prs, error).await {
                                    tracing::warn!(error = %e, "reporting the pull requests list failed");
                                }
                            });
                        }
                        if !resp.new_repos.is_empty() {
                            make_new_repos(client.clone(), cfg2.repos_root.clone(), caps.clone(), resp.new_repos);
                        }
                        if !resp.sign_ins.is_empty() {
                            start_sign_ins(&client, &cfg2, &caps, resp.sign_ins, &signed_in_again);
                        }
                        if !resp.titles.is_empty() {
                            write_titles(&client, &cfg2, resp.titles);
                        }
                        if let Some(request) = resp.worktree_cleanup.filter(|_| !cleaning.swap(true, Ordering::SeqCst)) {
                            let (dir, active, cleaned) = (cfg2.worktrees_dir.clone(), active.clone(), cleaned.clone());
                            tokio::spawn(async move {
                                let result = match request {
                                    WorktreeCleanupRequest::Preview => WorktreeCleanupResult::Preview(cleanup::preview(&dir, &active).await),
                                    WorktreeCleanupRequest::Remove { ids } => WorktreeCleanupResult::Removed(cleanup::remove(&dir, &active, &ids).await),
                                };
                                *cleaned.lock().await = Some(result);
                            });
                        }
                        if resp.update_requested && cfg2.allow_remote_update {
                            if !ids.is_empty() {
                                tracing::info!(active = ids.len(), "update requested; waiting until this machine is idle");
                            } else {
                                tracing::info!("update requested from the page; updating now");
                                let _ = client.update_ack().await;
                                match tokio::task::spawn_blocking(|| crate::updater::update(true)).await {
                                    Ok(Ok(r)) => tracing::info!(restarted = ?r.restarted, manual = ?r.needs_manual_restart, "update finished"),
                                    Ok(Err(e)) => tracing::error!(error = %e, "update failed"),
                                    Err(e) => tracing::error!(error = %e, "update task failed"),
                                }
                            }
                        }
                    }
                    Err(ClientError::NotRegistered) => {
                        tracing::warn!("control plane forgot us; re-registering");
                        register_with_backoff(&client, &cfg2, &caps, &active).await;
                        sent_commands = claude_commands(&*caps.lock().await);
                    }
                    Err(e) => tracing::warn!(error = %e, "heartbeat failed"),
                }
            }
        });
    }

    let mut backoff = Backoff::new(Duration::from_secs(30));
    let permits = Arc::new(Semaphore::new(cfg.parallel.max(1)));
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<Uuid>();
    let mut completed = 0usize;
    let cfg = Arc::new(cfg);
    loop {
        // Reap finished runs (non-blocking) so `completed` and `active` stay current.
        while let Ok(id) = done_rx.try_recv() {
            active.lock().await.remove(&id);
            completed += 1;
        }
        if let Some(max) = cfg.max_runs {
            if completed >= max {
                return Ok(());
            }
            // Claim no more than the runs left; wait for those in flight to end.
            if completed + active.lock().await.len() >= max {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        }
        // Wait for a free slot before asking for work, so we never claim more than we can run.
        let permit = match permits.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        // Offer both identities (shared across machines) and path names (what tasks
        // created before identities existed refer to).
        let repos: Vec<String> = {
            let c = caps.lock().await;
            let mut v: Vec<String> = c.repos.iter().flat_map(|r| [r.key().to_string(), r.name.clone()]).collect();
            v.sort();
            v.dedup();
            v
        };
        // Only ask for tasks of agents installed and signed in here.
        let agents: Vec<String> = caps.lock().await.claimable().iter().map(|a| a.as_str().to_string()).collect();
        if agents.is_empty() {
            drop(permit);
            // Every agent here is signed out: hold a claim for no repo anyway, so a sign-in
            // asked for on the page starts at once, and the claim ends (and tasks resume) as
            // soon as one is signed in again.
            let signed_out: Vec<String> = caps.lock().await.signed_out.iter().map(|s| s.agent.as_str().to_string()).collect();
            if !signed_out.is_empty() {
                let slots = Slots { parallel: cfg.parallel.max(1), active: active_count.load(Ordering::Relaxed) };
                let claimed = tokio::select! {
                    c = client.claim(&[], &[], &signed_out, &slots, budget_enabled, CLAIM_WAIT) => c,
                    _ = signed_in_again.notified() => continue,
                };
                match claimed {
                    Ok(Claimed::SignIns(jobs)) => start_sign_ins(&client, &cfg, &caps, jobs, &signed_in_again),
                    Ok(Claimed::Titles(jobs)) => write_titles(&client, &cfg, jobs),
                    Ok(Claimed::NewRepos(jobs)) => make_new_repos(client.clone(), cfg.repos_root.clone(), caps.clone(), jobs),
                    Ok(Claimed::Budgets(jobs)) => handle_budget_jobs(client.clone(), budget_dir.clone(), budget_ledger.clone(), or_client.clone(), jobs),
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(cfg.poll_interval.max(Duration::from_secs(10))).await,
                }
                continue;
            }
            tokio::time::sleep(cfg.poll_interval.max(Duration::from_secs(10))).await;
            continue;
        }
        let busy: Vec<String> = active
            .lock()
            .await
            .values()
            .filter(|(_, iso, _)| iso == "checkout")
            .map(|(repo, _, _)| repo.clone())
            .collect();
        // Our load, so the control plane can prefer a machine with more free slots.
        let slots = Slots { parallel: cfg.parallel.max(1), active: active_count.load(Ordering::Relaxed) };
        // Let the control plane hold the claim until a run is queued, so a new task starts at once.
        // While a repo is busy here, keep the wait short: when that run ends, the next claim must
        // say so, or a task for that repo would wait out the whole poll.
        let wait = if busy.is_empty() { CLAIM_WAIT } else { cfg.poll_interval };
        let asked = tokio::time::Instant::now();
        match client.claim(&repos, &busy, &agents, &slots, budget_enabled, wait).await {
            Ok(Claimed::NewRepos(jobs)) => {
                drop(permit);
                backoff.reset();
                make_new_repos(client.clone(), cfg.repos_root.clone(), caps.clone(), jobs);
            }
            Ok(Claimed::SignIns(jobs)) => {
                drop(permit);
                backoff.reset();
                start_sign_ins(&client, &cfg, &caps, jobs, &signed_in_again);
            }
            Ok(Claimed::Titles(jobs)) => {
                drop(permit);
                backoff.reset();
                write_titles(&client, &cfg, jobs);
            }
            Ok(Claimed::Budgets(jobs)) => {
                drop(permit);
                backoff.reset();
                handle_budget_jobs(client.clone(), budget_dir.clone(), budget_ledger.clone(), or_client.clone(), jobs);
            }
            Ok(Claimed::Run(run)) => {
                let run = *run;
                backoff.reset();
                // Record as active before locking `caps`, so a concurrent heartbeat sees it right away.
                active.lock().await.insert(run.id, (run.repo.clone(), run.isolation.clone(), Some(run.parent_id.unwrap_or(run.id))));
                active_count.fetch_add(1, Ordering::Relaxed);
                let repo_path = resolve_repo(&caps.lock().await.repos, &run.repo);
                let id = run.id;
                let (stop_tx, _) = watch::channel(false);
                let slot = Slot { id, active_count: active_count.clone(), done_tx: done_tx.clone(), running: running.clone(), _permit: permit };
                let client = client.clone();
                let cfg = cfg.clone();
                let stop = stop_tx.clone();
                let caps = caps.clone();
                let active = active.clone();
                let running_for_task = running.clone();
                let budget_dir_t = budget_dir.clone();
                let install_id_t = install_id.clone();
                let budget_ledger_t = budget_ledger.clone();
                let key_ledger_t = key_ledger.clone();
                let or_client_t = or_client.clone();
                // Held across the spawn, so a run that ends at once is removed after it is added.
                let mut map = running.lock().unwrap_or_else(|e| e.into_inner());
                let task = tokio::spawn(async move {
                    let _slot = slot;
                    execute_run(
                        &client, &cfg, run, repo_path, stop, &caps, &active, &running_for_task,
                        &budget_dir_t, &install_id_t, &budget_ledger_t, &key_ledger_t, or_client_t.as_ref(),
                    ).await;
                });
                map.insert(id, Running { stop: stop_tx, task: task.abort_handle(), ending: false });
            }
            Ok(Claimed::Nothing) => {
                drop(permit);
                backoff.reset();
                // A control plane that held the claim has waited already; an older one answers
                // at once, so poll it at the usual pace.
                tokio::time::sleep(cfg.poll_interval.saturating_sub(asked.elapsed())).await;
            }
            Err(ClientError::NotRegistered) => {
                drop(permit);
                register_with_backoff(&client, &cfg, &caps, &active).await;
            }
            Err(e) => {
                drop(permit);
                let wait = backoff.next_delay();
                tracing::warn!(error = %e, retry_in = ?wait, "claim failed");
                tokio::time::sleep(wait).await;
            }
        }
    }
}

/// The checkout a task should run in. An exact path name wins; otherwise the
/// checkouts with that identity, preferring the one whose folder is named after
/// the project, then the shortest path (a machine can hold several clones).
pub fn resolve_repo(repos: &[sidefleet_core::RepoInfo], wanted: &str) -> Option<PathBuf> {
    if let Some(r) = repos.iter().find(|r| r.name == wanted) {
        return Some(PathBuf::from(&r.path));
    }
    let project = wanted.rsplit('/').next().unwrap_or(wanted);
    repos
        .iter()
        .filter(|r| r.key() == wanted)
        .min_by_key(|r| {
            let folder = r.name.rsplit('/').next().unwrap_or(&r.name).to_ascii_lowercase();
            (folder != project, r.path.len(), r.path.clone())
        })
        .map(|r| PathBuf::from(&r.path))
}

async fn register_with_backoff(
    client: &ControlClient,
    cfg: &WorkerConfig,
    caps: &Arc<Mutex<Capabilities>>,
    active: &ActiveRuns,
) {
    let mut backoff = Backoff::new(Duration::from_secs(30));
    loop {
        let snapshot = caps.lock().await.clone();
        let ids: Vec<Uuid> = active.lock().await.keys().copied().collect();
        match client.register(&cfg.display_name, &snapshot, &ids).await {
            Ok(w) => {
                tracing::info!(worker = %w.id, control = %cfg.control_url, "registered with control plane");
                return;
            }
            Err(e) => {
                let wait = backoff.next_delay();
                tracing::warn!(error = %e, retry_in = ?wait, "register failed");
                tokio::time::sleep(wait).await;
            }
        }
    }
}

fn claude_commands(caps: &Capabilities) -> Vec<sidefleet_core::SlashCommand> {
    caps.agents.claude.as_ref().map(|c| c.commands.clone()).unwrap_or_default()
}

fn log_caps(caps: &Capabilities) {
    if let Some(c) = &caps.agents.claude {
        tracing::info!(version = %c.version, signed_in = c.signed_in, commands = c.commands.len(), error = c.sign_in_error.as_deref().unwrap_or(""), "claude code");
    }
    if let Some(c) = &caps.agents.codex {
        tracing::info!(version = %c.version, signed_in = ?c.signed_in, models = c.models.len(), "codex");
    }
    if let Some(o) = &caps.agents.opencode {
        tracing::info!(version = %o.version, models = o.models_total, "opencode");
    }
    if let Some(a) = &caps.agents.antigravity {
        tracing::info!(version = %a.version, signed_in = ?a.signed_in, models = a.models.len(), "antigravity");
    }
    if caps.agents.runnable().is_empty() {
        tracing::warn!("no coding agent found (claude, codex, opencode or agy); this machine will not take tasks");
    }
    if let Some(o) = &caps.agents.ollama {
        tracing::info!(version = %o.version, models = o.models.len(), "ollama found");
    }
    tracing::info!(count = caps.repos.len(), repos = ?caps.repos.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), "git checkouts");
}

/// Make the projects the page asked for, each in the background. A made one joins this
/// machine's repos at once, so the next claim offers it, and the control plane is told.
fn make_new_repos(client: ControlClient, root: PathBuf, caps: Arc<Mutex<Capabilities>>, jobs: Vec<sidefleet_core::NewRepoJob>) {
    for job in jobs {
        let (client, root, caps) = (client.clone(), root.clone(), caps.clone());
        tokio::spawn(async move {
            tracing::info!(name = %job.name, "making a new project");
            let out = crate::new_repo::create(&root, &job).await;
            if let Some(repo) = &out.repo {
                let mut c = caps.lock().await;
                if !c.repos.iter().any(|r| r.path == repo.path) {
                    c.repos.push(repo.clone());
                    c.repos.sort_by(|a, b| a.name.cmp(&b.name));
                }
            }
            if let Some(e) = &out.error {
                tracing::warn!(name = %job.name, error = %e, "could not make the new project");
            }
            for attempt in 1..=5u32 {
                match client.new_repo_done(job.id, out.repo.clone(), out.error.clone(), out.warning.clone()).await {
                    Ok(()) => break,
                    Err(e) => {
                        tracing::warn!(error = %e, attempt, "reporting the new project failed");
                        tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
                    }
                }
            }
        });
    }
}

/// A per-task git worktree: `<worktrees_dir>/<repo-slug>/<root run id>` on branch
/// `sidefleet/<first 8 of root id>`. Follow-ups reuse the root's worktree so the
/// agent's session (Claude Code keys sessions by cwd) resumes in the same place.
/// A run moved here from a machine that dropped starts from `resume_from`, the
/// task branch that machine pushed to `origin`. A fork starts from `start`, a
/// snapshot: the branch begins at the commit that was HEAD when it was taken,
/// and the files are then set to the snapshot.
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
    /// Where a fresh task branch began, when it began from the remote's default branch.
    pub from: Option<StartPoint>,
}

/// `origin/<default branch>` at a commit.
#[derive(Debug, Clone)]
pub struct StartPoint {
    pub reference: String,
    pub commit: String,
}

const FETCH_TIMEOUT: Duration = Duration::from_secs(8);

/// Fetch the default branch of `origin`; if HEAD is just behind it (an ancestor), return it
/// as the place to start from. Offline, no remote, a failed fetch, or local commits that are
/// not pushed all give `None`, so the task starts from HEAD as before.
async fn latest_default_branch(repo: &Path) -> Option<StartPoint> {
    use crate::checkpoint::git as timed_git;
    // Never wait on an SSH passphrase or host-key prompt; fail and start from HEAD instead.
    // A command the user set themselves is left alone.
    let custom_ssh = std::env::var_os("GIT_SSH_COMMAND").is_some() || timed_git(repo, &["config", "core.sshCommand"], None).await.is_ok();
    let batch: &[&str] = if custom_ssh { &[] } else { &["-c", "core.sshCommand=ssh -o BatchMode=yes"] };
    let head = timed_git(repo, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], None).await.ok();
    let branch = match head.as_deref().and_then(|h| h.strip_prefix("origin/")) {
        Some(b) if !b.is_empty() => b.to_string(),
        _ => {
            // origin/HEAD is not set locally (git remote add, no clone): ask the remote.
            let out = timed_git(repo, &[batch, &["ls-remote", "--symref", "origin", "HEAD"]].concat(), Some(FETCH_TIMEOUT)).await.ok()?;
            out.lines().find_map(|l| l.strip_prefix("ref: refs/heads/")?.split_whitespace().next().map(str::to_string))?
        }
    };
    let remote_ref = format!("refs/remotes/origin/{branch}");
    timed_git(repo, &[batch, &["fetch", "--quiet", "--no-tags", "origin", &format!("+refs/heads/{branch}:{remote_ref}")]].concat(), Some(FETCH_TIMEOUT)).await.ok()?;
    let commit = timed_git(repo, &["rev-parse", "--verify", "--quiet", &format!("{remote_ref}^{{commit}}")], None).await.ok()?;
    timed_git(repo, &["merge-base", "--is-ancestor", "HEAD", &commit], None).await.ok()?;
    Some(StartPoint { reference: format!("origin/{branch}"), commit })
}

pub async fn prepare_worktree(repo: &Path, repo_name: &str, root_id: Uuid, worktrees_dir: &Path, resume_from: Option<&str>, start: Option<&str>) -> Result<Worktree> {
    prepare_worktree_with_hooks(repo, repo_name, root_id, worktrees_dir, resume_from, start, false).await
}

async fn prepare_worktree_with_hooks(repo: &Path, repo_name: &str, root_id: Uuid, worktrees_dir: &Path, resume_from: Option<&str>, start: Option<&str>, disable_hooks: bool) -> Result<Worktree> {
    let wt = add_worktree(repo, repo_name, root_id, worktrees_dir, resume_from, start, disable_hooks).await?;
    copy_local_settings(repo, &wt.path).await;
    Ok(wt)
}

/// Claude Code keeps the person's "don't ask again" answers in the checkout's
/// `.claude/settings.local.json`, which git ignores, so a new worktree starts without
/// them and the agent is refused what was already allowed. Copy it in when the
/// worktree has none; one the agent saved there itself is left alone. Only while git
/// ignores it there, so a checkpoint never commits and pushes it.
async fn copy_local_settings(repo: &Path, worktree: &Path) {
    const LOCAL_SETTINGS: &str = ".claude/settings.local.json";
    let (src, dst) = (repo.join(LOCAL_SETTINGS), worktree.join(LOCAL_SETTINGS));
    if !src.is_file() || dst.exists() {
        return;
    }
    if git(worktree, &["check-ignore", "--quiet", LOCAL_SETTINGS]).await.is_err() {
        tracing::warn!(repo = %repo.display(), "{LOCAL_SETTINGS} is not ignored by git; not copying it into the task's worktree");
        return;
    }
    let copied = std::fs::create_dir_all(dst.parent().unwrap()).and_then(|()| std::fs::copy(&src, &dst));
    if let Err(e) = copied {
        tracing::warn!(error = %e, "could not copy {LOCAL_SETTINGS} into the task's worktree");
    }
}

/// The branch of a thread's worktree.
pub fn task_branch(root_id: Uuid) -> String {
    format!("sidefleet/{}", &root_id.simple().to_string()[..8])
}

async fn add_worktree(repo: &Path, repo_name: &str, root_id: Uuid, worktrees_dir: &Path, resume_from: Option<&str>, start: Option<&str>, disable_hooks: bool) -> Result<Worktree> {
    let slug: String = repo_name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let path = worktrees_dir.join(slug).join(root_id.to_string());
    let branch = task_branch(root_id);
    if path.join(".git").exists() {
        let current = git(&path, &["symbolic-ref", "--quiet", "--short", "HEAD"]).await.ok().filter(|b| !b.is_empty());
        return Ok(Worktree { path, branch: current.unwrap_or(branch), from: None });
    }
    std::fs::create_dir_all(path.parent().unwrap()).context("creating worktrees dir")?;
    let p = path.to_string_lossy().to_string();
    if let Some(from) = resume_from {
        let start = crate::checkpoint::fetch_branch(repo, from).await?;
        git_with_hooks_policy(repo, &["worktree", "add", "-B", &branch, &p, &start], disable_hooks).await?;
        return Ok(Worktree { path, branch, from: None });
    }
    // Create the branch at HEAD, or reuse it when it already exists (worker restarted).
    let branch_exists = git_with_hooks_policy(repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")], disable_hooks).await.is_ok();
    if branch_exists {
        git_with_hooks_policy(repo, &["worktree", "add", &p, &branch], disable_hooks).await?;
    } else if let Some(snap) = start {
        git_with_hooks_policy(repo, &["cat-file", "-e", &format!("{snap}^{{commit}}")], disable_hooks).await.context("the snapshot to fork from is not in this repo")?;
        let base = git_with_hooks_policy(repo, &["rev-parse", "--verify", "--quiet", &format!("{snap}^1")], disable_hooks).await.unwrap_or_else(|_| "HEAD".into());
        git_with_hooks_policy(repo, &["worktree", "add", "-b", &branch, &p, &base], disable_hooks).await?;
        snapshot::restore(&path, snap).await.context("setting up the forked files")?;
    } else {
        let from = latest_default_branch(repo).await;
        let base = from.as_ref().map_or("HEAD", |f| f.commit.as_str());
        git_with_hooks_policy(repo, &["worktree", "add", "-b", &branch, &p, base], disable_hooks).await?;
        return Ok(Worktree { path, branch, from });
    }
    Ok(Worktree { path, branch, from: None })
}

async fn git(repo: &Path, args: &[&str]) -> Result<String> {
    git_with_hooks_policy(repo, args, false).await
}

async fn git_with_hooks_policy(repo: &Path, args: &[&str], disable_hooks: bool) -> Result<String> {
    let mut cmd = tokio::process::Command::new("git");
    crate::env_clean::clean_child_env(&mut cmd);
    cmd.arg("-C").arg(repo);
    if disable_hooks {
        cmd.arg("-c").arg("core.hooksPath=/dev/null");
    }
    let out = cmd
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .context("running git")?;
    if !out.status.success() {
        anyhow::bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Download the images and files attached to the run into a private temporary
/// folder (outside the repo, so they never end up in a commit). One that cannot
/// be fetched is reported and left out. Returns the folder, the images and the files.
async fn fetch_attachments(client: &ControlClient, run: &Run) -> (Option<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    if run.images.is_empty() && run.files.is_empty() {
        return (None, vec![], vec![]);
    }
    let dir = std::env::temp_dir().join("sidefleet-images").join(run.id.to_string());
    let made = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)
    };
    if let Err(e) = made {
        let msg = format!("could not save the attached files ({e}); the task runs without them");
        let _ = client.post_events(run.id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
        return (None, vec![], vec![]);
    }
    let mut paths = Vec::with_capacity(run.images.len());
    for (n, img) in run.images.iter().enumerate() {
        let ext = match img.media_type.as_str() {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => "png",
        };
        let path = dir.join(format!("image-{}.{ext}", n + 1));
        let saved = match client.image(img.id).await {
            Ok(bytes) => std::fs::write(&path, bytes).map_err(anyhow::Error::from),
            Err(e) => Err(e),
        };
        match saved {
            Ok(()) => paths.push(path),
            Err(e) => {
                let msg = format!("could not fetch attached image {} ({e:#}); the task runs without it", n + 1);
                let _ = client.post_events(run.id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            }
        }
    }
    // Files keep their own names (the agent and the user refer to them by name),
    // in a folder of their own so a file named like `image-1.png` can't clash.
    let mut files = Vec::with_capacity(run.files.len());
    let files_dir = dir.join("files");
    if !run.files.is_empty() {
        if let Err(e) = std::fs::create_dir_all(&files_dir) {
            let msg = format!("could not save the attached files ({e}); the task runs without them");
            let _ = client.post_events(run.id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            return (Some(dir), paths, vec![]);
        }
    }
    for (n, f) in run.files.iter().enumerate() {
        let path = files_dir.join(attachment_file_name(&f.name, n, &files));
        let saved = match client.file(f.id).await {
            Ok(bytes) => std::fs::write(&path, bytes).map_err(anyhow::Error::from),
            Err(e) => Err(e),
        };
        match saved {
            Ok(()) => files.push(path),
            Err(e) => {
                let msg = format!("could not fetch attached file {} ({e:#}); the task runs without it", f.name);
                let _ = client.post_events(run.id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            }
        }
    }
    (Some(dir), paths, files)
}

/// A safe name for the `n`th attached file: only its last path part (the control
/// plane already cleans it; a worker does not rely on that), numbered if another
/// file already took it.
fn attachment_file_name(name: &str, n: usize, taken: &[PathBuf]) -> String {
    let base = std::path::Path::new(name).file_name().and_then(|s| s.to_str()).unwrap_or("");
    let base = if base.is_empty() || base.starts_with('.') || base.contains(['/', '\\']) { format!("file-{}", n + 1) } else { base.to_string() };
    if taken.iter().any(|p| p.file_name().and_then(|s| s.to_str()) == Some(base.as_str())) {
        format!("{}-{base}", n + 1)
    } else {
        base
    }
}

/// Execute one claimed run: forward events as they arrive, poll for stop, report the outcome.
/// `stop_tx` stops the agent; the heartbeat sends on it for a run the control plane already ended.
#[allow(clippy::too_many_arguments)]
async fn execute_run(
    client: &ControlClient,
    cfg: &WorkerConfig,
    run: Run,
    repo_path: Option<PathBuf>,
    stop_tx: watch::Sender<bool>,
    caps: &Mutex<Capabilities>,
    active: &ActiveRuns,
    running: &RunningMap,
    budget_dir: &Path,
    install_id: &str,
    budget_ledger: &crate::budget::BudgetLedger,
    key_ledger: &crate::budget::KeyLedger,
    or_client: Option<&crate::openrouter::OpenRouterClient>,
) {
    let run_id = run.id;
    tracing::info!(run_id = %run_id, repo = %run.repo, agent = %run.agent, model = %run.model, isolation = %run.isolation, "executing run");
    let claimed_at = std::time::Instant::now();

    let Some(repo_dir) = repo_path else {
        let msg = format!("repo {} is no longer present under {}", run.repo, cfg.repos_root.display());
        let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
        let _ = client.finish(run_id, RunStatus::Failed, Some(json!({"error": msg})), None, None).await;
        return;
    };

    if run.kind == "handoff" {
        // Sends files from the checkout's git store: no worktree needed.
        let (status, result) = match run_handoff(client, &run, &repo_dir).await {
            Ok(branch) => (RunStatus::Succeeded, json!({"branch": branch})),
            Err(e) => {
                let msg = sidefleet_core::redact::redact(&format!("{e:#}"));
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                (RunStatus::Failed, json!({"error": msg}))
            }
        };
        report_finish(client, active, run_id, status, result, None, None).await;
        return;
    }

    // Where the agent works: its own worktree and branch, or the checkout itself.
    let mut pre_events: Vec<NewEvent> = Vec::new();
    // The worktree and branch to checkpoint, for a run that may move if this machine drops.
    let mut checkpoints: Option<(PathBuf, String)> = None;
    let root_id = run.parent_id.unwrap_or(run.id);
    let mut fork_from = run.fork_commit.clone().filter(|c| snapshot::is_commit_id(c));
    let mut resume_from_branch = run.resume_from_branch.clone();
    // A fork whose files another machine sent: fetch them, and start from them as from a snapshot here.
    let mut received: Option<String> = None;
    if run.forked_from.is_some() && run.isolation == "worktree" && fork_from.is_none() {
        if let Some(b) = resume_from_branch.take() {
            match handoff::receive(&repo_dir, &b).await {
                Ok(sha) => {
                    fork_from = Some(sha);
                    received = Some(b);
                }
                Err(e) => pre_events.push(NewEvent {
                    kind: "error".into(),
                    payload: json!({"message": sidefleet_core::redact::redact(&format!(
                        "The files from the thread this was forked from didn't come along (could not fetch {b} from origin: {e:#}). It starts from this machine's copy of the repo."
                    ))}),
                }),
            }
        }
    }
    let fork_from = fork_from.as_deref();
    let mut in_worktree = false;
    let mut branch: Option<String> = None;
    let cwd = if run.isolation == "worktree" {
        let mut resume_from = resume_from_branch.as_deref();
        let mut prepared = prepare_worktree_with_hooks(&repo_dir, &run.repo, root_id, &cfg.worktrees_dir, resume_from, fork_from, run.budget_id.is_some()).await;
        if let (Err(e), Some(from)) = (&prepared, resume_from) {
            pre_events.push(NewEvent {
                kind: "error".into(),
                payload: json!({"message": format!("could not continue from {from} on origin ({e:#}); starting from this machine's HEAD")}),
            });
            resume_from = None;
            prepared = prepare_worktree_with_hooks(&repo_dir, &run.repo, root_id, &cfg.worktrees_dir, None, fork_from, run.budget_id.is_some()).await;
        }
        match prepared {
            Ok(wt) => {
                in_worktree = true;
                branch = Some(wt.branch.clone());
                pre_events.push(NewEvent {
                    kind: "workspace".into(),
                    payload: json!({"mode": "worktree", "path": wt.path.to_string_lossy(), "branch": wt.branch, "repo": repo_dir.to_string_lossy(), "resumed_from": resume_from, "from": wt.from.as_ref().map(|f| json!({"ref": f.reference, "commit": f.commit}))}),
                });
                if run.failover {
                    checkpoints = Some((wt.path.clone(), task_branch(root_id)));
                }
                wt.path
            }
            Err(e) if fork_from.is_some() => {
                // Running a fork in the checkout would lose the files it continues from.
                let msg = format!("could not set up the forked worktree: {e:#}");
                pre_events.push(NewEvent { kind: "error".into(), payload: json!({"message": msg}) });
                let _ = client.post_events(run_id, pre_events).await;
                report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
                return;
            }
            Err(e) => {
                pre_events.push(NewEvent {
                    kind: "workspace".into(),
                    payload: json!({"mode": "checkout", "path": repo_dir.to_string_lossy(), "note": format!("could not create a worktree ({e:#}); running in the checkout instead")}),
                });
                repo_dir.clone()
            }
        }
    } else {
        pre_events.push(NewEvent { kind: "workspace".into(), payload: json!({"mode": "checkout", "path": repo_dir.to_string_lossy()}) });
        repo_dir.clone()
    };
    if let Err(e) = client.post_events(run_id, pre_events).await {
        tracing::warn!(error = %e, "posting workspace event failed");
    }
    if let Some(b) = &received {
        // The worktree has the files now; the branch on origin was only the way here.
        handoff::clean_up(&repo_dir, b).await;
    }
    // A fork's transcript says its files are here; say otherwise when they aren't.
    let fork_files_here = in_worktree && fork_from.is_some();

    if run.kind == "restore" {
        let (status, result) = match run_restore(client, &run, root_id, &cwd, in_worktree).await {
            Ok(sha) => (RunStatus::Succeeded, json!({"restored_to": sha})),
            Err(e) => {
                let msg = format!("{e:#}");
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                (RunStatus::Failed, json!({"error": msg}))
            }
        };
        report_finish(client, active, run_id, status, result, None, None).await;
        return;
    }

    if run.kind == "merge" {
        let (status, result) = match run_merge(client, &run, root_id, &cwd, branch.as_deref()).await {
            Ok(pr) => (RunStatus::Succeeded, json!({"pr": pr})),
            Err(e) => {
                let msg = sidefleet_core::redact::redact(&format!("{e:#}"));
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                (RunStatus::Failed, json!({"error": msg}))
            }
        };
        report_finish(client, active, run_id, status, result, None, None).await;
        return;
    }

    if run.kind == "pr" {
        let task_br = in_worktree.then(|| task_branch(root_id));
        let (status, result) = match run_pr(client, cfg, &run, root_id, &cwd, task_br.as_deref()).await {
            Ok(pr) => (RunStatus::Succeeded, json!({"pr": pr})),
            Err(e) => {
                let msg = sidefleet_core::redact::redact(&format!("{e:#}"));
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                (RunStatus::Failed, json!({"error": msg}))
            }
        };
        report_finish(client, active, run_id, status, result, None, None).await;
        return;
    }

    if run.kind == "integrate" {
        let task_br = in_worktree.then(|| task_branch(root_id));
        let (status, result) = match run_integrate(client, &run, &cwd, task_br.as_deref()).await {
            Ok(i) => (RunStatus::Succeeded, json!({"integrated": {"branch": i.branch, "commit": i.commit, "files": i.files}})),
            Err(f) => {
                let msg = sidefleet_core::redact::redact(&f.message);
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                let mut result = json!({"error": msg});
                if !f.conflicts.is_empty() {
                    result["conflicts"] = json!(f.conflicts);
                }
                (RunStatus::Failed, result)
            }
        };
        report_finish(client, active, run_id, status, result, None, None).await;
        return;
    }

    // Name the thread while its first message gets going.
    let topic = crate::topic::wanted(&run).then(|| tokio::spawn(name_thread(client.clone(), run_id, run.agent, cfg.bins().of(run.agent).to_string(), run.task.clone())));
    let _topic_guard = topic.as_ref().map(|t| AbortOnDrop(t.abort_handle()));

    if in_worktree {
        set_up_worktree(client, run_id, &repo_dir, &cwd).await;
    }

    // The tree before the agent starts, and the one the thread started from, to diff against afterwards.
    let setup_at = std::time::Instant::now();
    let before = match diff::point(&cwd).await {
        Ok(t) => Some(t),
        Err(e) => {
            tracing::debug!(error = %e, "no snapshot before the run");
            None
        }
    };
    let point_at = std::time::Instant::now();
    let base = match &before {
        Some(b) => diff::thread_base(&cwd, root_id, b).await,
        None => None,
    };
    let base_at = std::time::Instant::now();
    // Kept as a commit too, to restore to or fork from later.
    let before_commit = match &before {
        Some(p) => snapshot::keep(&cwd, &p.tree, &snapshot::ref_name(root_id, run_id, "before")).await.map_err(|e| tracing::warn!(error = %format!("{e:#}"), "keeping the snapshot failed")).ok(),
        None => None,
    };
    let diff_cwd = cwd.clone();
    let mut pages = crate::page::Pages::new(cwd.clone());

    let keep_at = std::time::Instant::now();
    let (images_dir, images, files) = fetch_attachments(client, &run).await;
    // What runs before the agent starts, so slow git work ahead of each turn shows up.
    let ms = |d: Duration| d.as_millis() as u64;
    tracing::debug!(
        run_id = %run_id,
        workdir_ms = ms(setup_at - claimed_at),
        point_ms = ms(point_at - setup_at),
        thread_base_ms = ms(base_at - point_at),
        snapshot_ms = ms(keep_at - base_at),
        images_ms = ms(keep_at.elapsed()),
        total_ms = ms(claimed_at.elapsed()),
        "ready to start the agent"
    );

    let bin = cfg.bins().of(run.agent);
    let permission_mode = run.permission_mode.clone().unwrap_or_else(|| cfg.permission_mode.clone());
    let stop_rx = stop_tx.subscribe();

    // The org's enforcement mode, from the claim. A control plane that doesn't say (one
    // from before the control plane) checks nothing: the same as `off`.
    let enforcement = run.enforcement.as_deref().unwrap_or("off");
    let checked = run.agent == Agent::Claude && matches!(enforcement, "watch" | "balanced" | "strict");
    let watch_only = enforcement == "watch";

    // Claude Code's tool calls come to us over a socket: each one from the policy hook (the
    // org's policies, checked with the control plane) and, with "Ask me", its permission
    // prompts, which go to the page.
    let mut bridge = None;
    if run.agent == Agent::Claude && cfg.approval_exe.is_some() && (checked || permission_mode == ASK_MODE) {
        match start_approvals(client, cfg, run_id, &stop_tx, &cwd, !watch_only) {
            Ok(b) => bridge = Some(b),
            Err(e) => {
                let what = if permission_mode == ASK_MODE { "\"Ask me\" or the policy check" } else { "the policy check" };
                let msg = if checked && !watch_only {
                    format!("could not set up {what} ({e:#}); only reads go ahead, other tool calls are refused")
                } else {
                    format!("could not set up {what} ({e:#}); tool calls that need approval are refused, as with Read & edit files")
                };
                tracing::warn!(run_id = %run_id, "{msg}");
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            }
        }
    }
    let approval = match (&bridge, &cfg.approval_exe) {
        (Some(b), Some(exe)) if permission_mode == ASK_MODE => {
            Some(ApprovalHook { exe: exe.clone(), socket: b.socket.clone(), timeout: cfg.approval_timeout, watch: false })
        }
        _ => None,
    };
    // Without a bridge the hook finds no worker on the socket: it fails closed when the org
    // enforces, and lets everything through when it only watches.
    let policy_hook = match (checked, &cfg.approval_exe) {
        (true, Some(exe)) => Some(ApprovalHook {
            exe: exe.clone(),
            socket: bridge.as_ref().map_or_else(|| approval::socket_dir(run_id).join("a.sock"), |b| b.socket.clone()),
            timeout: cfg.approval_timeout,
            watch: watch_only,
        }),
        _ => None,
    };

    // Budgeted run pre-mint atomic gate (R1) + scoped OpenRouter key minting.
    let mut minted_budget_key: Option<(Uuid, crate::openrouter::MintedKey)> = None;
    let is_budgeted = run.budget_id.is_some();
    if let (Some(budget_id), Some(cap_micros)) = (run.budget_id, run.budget_cap_micros) {
        let is_judge = run.review_of.is_some();
        let Some(or_c) = or_client else {
            let msg = "OpenRouter client unavailable for budgeted run".to_string();
            let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
            return;
        };
        let mgmt_key = match crate::budget::load_management_key(budget_dir) {
            Ok(Some(k)) => k,
            Ok(None) => {
                let msg = "OpenRouter management key missing on worker".to_string();
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
                return;
            }
            Err(e) => {
                let msg = format!("OpenRouter management key error: {e}");
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
                return;
            }
        };
        let key_name = crate::budget::format_key_name(install_id, run_id, 1);
        if let Err(e) = budget_ledger.authorize_mint_key(budget_id, cap_micros, is_judge, Some(&key_name)) {
            let msg = format!("worker refused to mint budget key: {e}");
            let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
            return;
        }
        if let Err(e) = key_ledger.record_minting(run_id, budget_id, key_name.clone(), cap_micros) {
            let _ = budget_ledger.settle_unsettled_key(&key_name);
            let msg = format!("failed to persist pre-mint key WAL: {e}");
            let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
            report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
            return;
        }
        let key_expires_at = chrono::Utc::now() + chrono::Duration::hours(6);
        match or_c.mint_key(&mgmt_key, &key_name, cap_micros, Some(key_expires_at)).await {
            Ok(minted) => {
                let _ = key_ledger.mark_active(&minted.name, minted.hash.clone(), minted.expires_at);
                minted_budget_key = Some((budget_id, minted));
            }
            Err(e) => {
                let _ = budget_ledger.settle_unsettled_key(&key_name);
                let _ = key_ledger.remove_by_name(&key_name);
                let msg = format!("failed to mint scoped OpenRouter key: {e}");
                let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
                report_finish(client, active, run_id, RunStatus::Failed, json!({"error": msg}), None, None).await;
                return;
            }
        }
    }

    let spec = AgentSpec {
        agent: run.agent,
        bin: bin.to_string(),
        // A fork's agent gets the earlier conversation ahead of the new message.
        task: match &run.context {
            Some(c) if !c.is_empty() && run.forked_from.is_some() && !fork_files_here => {
                format!("{}\n\n{}", sidefleet_core::fork_context_without_files(c), run.task)
            }
            Some(c) if !c.is_empty() => format!("{c}\n\n{}", run.task),
            _ => run.task.clone(),
        },
        model: run.model.clone(),
        effort: run.effort.clone(),
        cwd,
        permission_mode,
        max_turns: cfg.max_turns,
        extra_args: cfg.extra_args.clone(),
        resume_session_id: run.resume_session_id.clone(),
        images,
        files,
        approval,
        policy_hook,
        mcp_exe: if run.agent == Agent::Claude { cfg.approval_exe.clone() } else { None },
        budgeted: is_budgeted,
        openrouter_key: minted_budget_key.as_ref().map(|(_, m)| m.key.clone()),
    };

    let (event_tx, mut event_rx) = mpsc::channel::<NewEvent>(256);

    let exec = tokio::spawn(agent::execute(spec, event_tx, stop_rx));
    if is_budgeted {
        // Ensure `end_finished_run` aborts ONLY the inner agent task, never this outer supervisor,
        // so the async key-revocation and billed-spend finalizer ALWAYS runs.
        if let Some(entry) = running.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&run_id) {
            entry.task = exec.abort_handle();
        }
    }
    // A run cut off by `end_finished_run` takes its agent with it.
    let _exec_guard = AbortOnDrop(exec.abort_handle());

    // Failover runs push a checkpoint of their branch after file changes. Never
    // for other runs: pushing is outward-facing and opt-in.
    let change_tx = checkpoints.map(|(path, branch)| {
        let (tx, rx) = mpsc::unbounded_channel::<()>();
        tokio::spawn(checkpoint::run(client.clone(), run_id, path, branch, rx, stop_tx.subscribe(), checkpoint::MIN_INTERVAL));
        tx
    });

    // Watches for a stop on its own, so one is noticed even while the agent is silent
    // or its output is slow to post.
    let watcher = {
        let client = client.clone();
        let stop_tx = stop_tx.clone();
        tokio::spawn(async move {
            stop_requested(&client, run_id).await;
            let _ = stop_tx.send(true);
        })
    };

    // Forwarder: sends each event immediately, and the text the agent is writing
    // every LIVE_TEXT_EVERY.
    let forwarder = {
        let client = client.clone();
        let stop_tx = stop_tx.clone();
        tokio::spawn(async move {
            let mut changes = ChangeTracker::default();
            let mut backoff = Backoff::new(Duration::from_secs(10));
            let mut live = LiveText::default();
            loop {
                tokio::select! {
                    ev = event_rx.recv() => {
                        let Some(mut ev) = ev else { break };
                        // Batch whatever else is already waiting; an event with images or a page goes on its own.
                        let heavy = |e: &NewEvent| e.payload.get("images").is_some() || e.payload.get("page").is_some();
                        let mut batch = Vec::new();
                        pages.observe(&mut ev);
                        live.route(ev, &mut batch, tokio::time::Instant::now());
                        while batch.last().is_none_or(|e| !heavy(e)) && batch.len() < 100 {
                            let Ok(mut more) = event_rx.try_recv() else { break };
                            pages.observe(&mut more);
                            live.route(more, &mut batch, tokio::time::Instant::now());
                        }
                        if batch.is_empty() {
                            continue;
                        }
                        if let Some(ctl) = deliver(&client, run_id, batch.clone(), &mut backoff).await {
                            if ctl.stop_requested || ctl.status != RunStatus::Running {
                                let _ = stop_tx.send(true);
                            }
                        }
                        // After the post, so a run moved elsewhere is already stopped here.
                        if let Some(tx) = &change_tx {
                            // Every event must be observed (tool_use records what a later result closes).
                            let mut changed = false;
                            for e in &batch {
                                changed |= changes.observe(e);
                            }
                            if changed {
                                let _ = tx.send(());
                            }
                        }
                    }
                    _ = tokio::time::sleep_until(live.due.unwrap_or_else(tokio::time::Instant::now)), if live.due.is_some() => {
                        if let Some(text) = live.take(tokio::time::Instant::now()) {
                            match client.post_live(run_id, &text).await {
                                Ok(true) => {}
                                Ok(false) => live.off = true,
                                Err(e) => tracing::debug!(error = %e, "posting live text failed"),
                            }
                        }
                    }
                }
            }
        })
    };

    let mut outcome = match exec.await {
        Ok(o) => o,
        Err(e) if e.is_cancelled() => agent::Outcome::new(RunStatus::Stopped, json!({"reason": "stopped by control plane"})),
        Err(e) => agent::Outcome::new(RunStatus::Failed, json!({"error": format!("executor task panicked: {e}")})),
    };

    // Outer non-aborted async budget finalizer: ALWAYS reads billed usage, posts idempotent spend,
    // classifies key_expired vs budget_exhausted on failure, and revokes the scoped OpenRouter key.
    if let Some((budget_id, minted)) = minted_budget_key {
        if let (Some(or_c), Ok(Some(mgmt_key))) = (or_client, crate::budget::load_management_key(budget_dir)) {
            let mut usage_read: Option<crate::openrouter::KeyUsage> = None;
            for attempt in 0..3u64 {
                match or_c.get_key_usage(&mgmt_key, &minted.hash).await {
                    Ok(u) => {
                        usage_read = Some(u);
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(key = %minted.name, attempt, error = %e, "OpenRouter usage read failed; retrying");
                        tokio::time::sleep(Duration::from_millis(300 * (attempt + 1))).await;
                    }
                }
            }

            if let Some(u) = usage_read {
                let usage_micros = u.usage_micros;
                let key_expired = u.expired;
                if outcome.status == RunStatus::Failed {
                    let err_text = outcome.result.to_string();
                    let kind = crate::budget::classify_budget_error(&err_text, usage_micros, minted.limit_micros, key_expired);
                    if let Some(reason) = kind.reason() {
                        outcome.result = json!({
                            "error": reason,
                            "budget_failure": match kind {
                                crate::budget::BudgetFailureKind::KeyExpired => "key_expired",
                                crate::budget::BudgetFailureKind::BudgetExhausted => "budget_exhausted",
                                crate::budget::BudgetFailureKind::Other => "other",
                            },
                            "billed_usd": crate::budget::micros_to_usd(usage_micros),
                            "cap_usd": crate::budget::micros_to_usd(minted.limit_micros),
                            "partial_result": outcome.result,
                        });
                    }
                }
                let _ = budget_ledger.record_billed_spend_for_key(budget_id, Some(&minted.name), &minted.hash, usage_micros);
                let _ = key_ledger.mark_revoking(&minted.name, Some(usage_micros), false, false);

                let mut revoked = false;
                for attempt in 0..3u64 {
                    match or_c.delete_key(&mgmt_key, &minted.hash).await {
                        Ok(()) => {
                            revoked = true;
                            break;
                        }
                        Err(e) => {
                            tracing::warn!(key = %minted.name, attempt, error = %e, "OpenRouter key revoke failed; retrying");
                            tokio::time::sleep(Duration::from_millis(300 * (attempt + 1))).await;
                        }
                    }
                }

                let spend_req = sidefleet_core::BudgetSpendRequest {
                    worker_id: cfg.worker_id.clone(),
                    budget_id,
                    key_hash: minted.hash.clone(),
                    key_name: minted.name.clone(),
                    limit_micros: minted.limit_micros,
                    billed_micros: usage_micros,
                    revoked,
                };
                let mut spend_reported = false;
                for attempt in 0..3u64 {
                    if client.report_budget_spend(run_id, &spend_req).await.is_ok() {
                        spend_reported = true;
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(300 * (attempt + 1))).await;
                }
                let _ = key_ledger.mark_revoking(&minted.name, Some(usage_micros), revoked, spend_reported);

                if revoked && spend_reported {
                    let _ = key_ledger.remove_by_name(&minted.name);
                }
            } else {
                tracing::warn!(key = %minted.name, "keeping OpenRouter key record for later usage recovery");
                let _ = key_ledger.mark_revoking(&minted.name, None, false, false);
            }
        }
    }
    watcher.abort();
    // Executor dropped its sender; forwarder drains the channel and exits.
    let _ = forwarder.await;
    drop(bridge);
    if let Some(dir) = images_dir {
        let _ = std::fs::remove_dir_all(dir);
    }

    // What this turn changed, sent before the outcome so it lands while the run is still live.
    // This is git over the whole tree, which can be slow or hang: it gives way to a stop
    // (the agent is gone, so nothing else is listening for one) and to a time limit.
    if let Some(before) = &before {
        let record = record_changes(client, run_id, root_id, &diff_cwd, base.as_ref(), before, before_commit.as_deref());
        let already_stopped = outcome.status == RunStatus::Stopped;
        let skipped = tokio::select! {
            _ = record => None,
            _ = stop_requested(client, run_id), if !already_stopped => Some("the run was stopped"),
            _ = tokio::time::sleep(RECORD_CHANGES_LIMIT) => Some("it took too long"),
        };
        if let Some(why) = skipped {
            tracing::warn!(run_id = %run_id, why, "gave up recording the run's changes");
            let msg = format!("This turn's changes were not recorded: {why}.");
            let _ = client.post_events(run_id, vec![NewEvent { kind: "error".into(), payload: json!({"message": msg}) }]).await;
        }
    }
    if in_worktree {
        if let Ok(now) = checkpoint::git(&diff_cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"], Some(Duration::from_secs(5))).await {
            if !now.is_empty() && branch.as_deref() != Some(now.as_str()) {
                let ev = NewEvent {
                    kind: "workspace".into(),
                    payload: json!({"mode": "worktree", "path": diff_cwd.to_string_lossy(), "branch": now, "repo": repo_dir.to_string_lossy()}),
                };
                if let Err(e) = client.post_events(run_id, vec![ev]).await {
                    tracing::warn!(error = %e, "posting updated branch failed");
                }
            }
        }
    }

    // A quick task can be done before its topic is: the control plane takes it only while the run is live.
    if let Some(topic) = topic.filter(|_| outcome.status != RunStatus::Stopped && outcome.signed_out.is_none()) {
        tokio::select! {
            _ = topic => {}
            _ = stop_requested(client, run_id) => {}
            _ = tokio::time::sleep(TOPIC_GRACE) => tracing::debug!(run_id = %run_id, "finished without a topic"),
        }
    }

    // Its sign-in is gone: take no more tasks for it here, and give this one back.
    if let Some(msg) = &outcome.signed_out {
        signin::mark(&mut *caps.lock().await, run.agent, msg);
    }
    report_finish(client, active, run_id, outcome.status, outcome.result, outcome.usage_limit, outcome.signed_out).await;
}

/// Sign agents in, as the page asked. `signed_in` is told when one is, so a claim held
/// while every agent was signed out ends and tasks resume at once.
fn start_sign_ins(client: &ControlClient, cfg: &WorkerConfig, caps: &Arc<Mutex<Capabilities>>, jobs: Vec<sidefleet_core::SignInJob>, signed_in: &Arc<tokio::sync::Notify>) {
    for job in jobs {
        let bin = cfg.bins().of(job.agent).to_string();
        tracing::info!(agent = %job.agent, "signing in, as asked on the page");
        let (client, caps, signed_in) = (client.clone(), caps.clone(), signed_in.clone());
        tokio::spawn(async move {
            if signin::run(client, job, bin, caps).await {
                signed_in.notify_waiters();
            }
        });
    }
}

/// Have threads' agents name them again, as the page asked, and report each title.
fn write_titles(client: &ControlClient, cfg: &WorkerConfig, jobs: Vec<sidefleet_core::TitleJob>) {
    for job in jobs {
        let bin = cfg.bins().of(job.agent).to_string();
        tracing::info!(agent = %job.agent, "writing a thread's title again, as asked on the page");
        let client = client.clone();
        tokio::spawn(async move {
            let done = match crate::topic::write_again(job.agent, &bin, &job.messages, job.previous.as_deref()).await {
                Ok(title) => sidefleet_core::TitleDone { title: Some(title), error: None },
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), "no new title");
                    sidefleet_core::TitleDone { title: None, error: Some(format!("{} couldn't name it: {e:#}", job.agent.display_name())) }
                }
            };
            if let Err(e) = client.title_done(job.id, &done).await {
                tracing::warn!(error = %e, "reporting the title failed");
            }
        });
    }
}

/// How long snapshotting and diffing a finished turn may take before the run is
/// reported without it, so a stuck git cannot hold the thread forever.
const RECORD_CHANGES_LIMIT: Duration = Duration::from_secs(300);

/// Snapshot the tree after the turn and post its snapshot and diff events.
async fn record_changes(
    client: &ControlClient,
    run_id: Uuid,
    root_id: Uuid,
    cwd: &Path,
    base: Option<&diff::Point>,
    before: &diff::Point,
    before_commit: Option<&str>,
) {
    let after = match diff::snapshot(cwd).await {
        Ok(after) => after,
        Err(e) => {
            tracing::warn!(error = %e, "no snapshot after the run");
            return;
        }
    };
    let mut events = Vec::new();
    if let Some(before_commit) = before_commit {
        match snapshot::keep(cwd, &after, &snapshot::ref_name(root_id, run_id, "after")).await {
            // before_tree lets the control plane tell whether two runs started from the same files.
            Ok(c) => events.push(NewEvent { kind: "snapshot".into(), payload: json!({"before": before_commit, "after": c, "before_tree": before.tree}) }),
            Err(e) => tracing::warn!(error = %format!("{e:#}"), "keeping the snapshot failed"),
        }
    }
    if let Some(payload) = diff::diff_event(cwd, base, before, &after).await {
        events.push(NewEvent { kind: "diff".into(), payload });
    }
    if !events.is_empty() {
        if let Err(e) = client.post_events(run_id, events).await {
            tracing::warn!(error = %e, "posting diff failed");
        }
    }
}

/// Resolves once the page asks to stop the run, or the run is no longer running.
async fn stop_requested(client: &ControlClient, run_id: Uuid) {
    let mut poll = tokio::time::interval(Duration::from_secs(1));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        poll.tick().await;
        match client.control(run_id).await {
            Ok(ctl) if ctl.stop_requested || ctl.status != RunStatus::Running => return,
            Ok(_) => {}
            Err(e) => tracing::debug!(error = %e, "control poll failed"),
        }
    }
}

/// Run the repo's worktree setup if this worktree hasn't had it, telling the page.
/// Goes ahead with the task whatever happens; a stop ends the setup and the agent's
/// own stop watcher then ends the run.
async fn set_up_worktree(client: &ControlClient, run_id: Uuid, repo: &Path, worktree: &Path) {
    let post = |payload| async move {
        if let Err(e) = client.post_events(run_id, vec![NewEvent { kind: "worktree_setup".into(), payload }]).await {
            tracing::warn!(error = %e, "posting the worktree setup failed");
        }
    };
    let plan = match setup::plan(repo, worktree).await {
        Ok(Some(plan)) => plan,
        Ok(None) => return,
        Err(problem) => return post(json!({"state": "done", "copied": [], "problems": [problem]})).await,
    };
    post(json!({"state": "running"})).await;
    tokio::select! {
        out = setup::run(repo, worktree, plan) => post(json!({"state": "done", "copied": out.copied, "ran": out.ran, "problems": out.problems})).await,
        () = stop_requested(client, run_id) => {}
    }
}

/// How long a finished run waits for its thread's topic.
const TOPIC_GRACE: Duration = Duration::from_secs(8);

/// Have the thread's agent write its topic, and tell the control plane.
async fn name_thread(client: ControlClient, run_id: Uuid, agent: Agent, bin: String, task: String) {
    match crate::topic::write(agent, &bin, &task).await {
        Ok(title) => {
            let ev = NewEvent { kind: sidefleet_core::TITLE_EVENT.into(), payload: json!({"title": title}) };
            if let Err(e) = client.post_events(run_id, vec![ev]).await {
                tracing::warn!(error = %e, "posting the topic failed");
            }
        }
        Err(e) => tracing::warn!(run_id = %run_id, error = %format!("{e:#}"), "no topic for this thread"),
    }
}

/// How long a batch of events is retried while the control plane can't be reached.
/// After that it is given up, so an outage can't hold the agent up for good.
const DELIVER_FOR: Duration = Duration::from_secs(300);

/// Post `batch`, retrying while the control plane can't be reached. A post refused
/// as it is ([`Rejected`]: a firewall in front of the server, a size limit) is never
/// sent again unchanged: its events go one by one, and one still refused is replaced
/// by a note on the page. The control answer of the last post that went through.
async fn deliver(client: &ControlClient, run_id: Uuid, batch: Vec<NewEvent>, backoff: &mut Backoff) -> Option<RunControl> {
    // Events to post, and whether they are the note for a refused event.
    let mut queue = VecDeque::from([(batch, false)]);
    let mut ctl = None;
    while let Some((events, is_note)) = queue.pop_front() {
        let since = tokio::time::Instant::now();
        loop {
            let e = match client.post_events(run_id, events.clone()).await {
                Ok(c) => {
                    backoff.reset();
                    ctl = Some(c);
                    break;
                }
                Err(e) => e,
            };
            if let Some(r) = e.downcast_ref::<Rejected>() {
                if events.len() > 1 {
                    tracing::warn!(error = %r, events = events.len(), "control plane refused a batch of events; sending them one by one");
                    // Ahead of whatever is still queued, in their order.
                    for ev in events.into_iter().rev() {
                        queue.push_front((vec![ev], false));
                    }
                } else {
                    tracing::warn!(error = %r, kind = %events[0].kind, "control plane refused an event; leaving it out");
                    if !is_note {
                        queue.push_front((vec![refused_note(r)], true));
                    }
                }
                break;
            }
            if since.elapsed() >= DELIVER_FOR {
                tracing::warn!(error = %e, events = events.len(), "giving up posting events");
                break;
            }
            let wait = backoff.next_delay();
            tracing::warn!(error = %e, retry_in = ?wait, "posting events failed");
            tokio::time::sleep(wait).await;
        }
    }
    ctl
}

/// What the page shows in place of output the control plane refused. `message` is
/// for pages that predate the `omitted` kind.
fn refused_note(r: &Rejected) -> NewEvent {
    let msg = format!(
        "Some of the agent's output isn't shown: the server refused it ({}). A firewall in front of the server can mistake code or logs for an attack.",
        r.status
    );
    NewEvent { kind: "omitted".into(), payload: json!({"message": msg, "status": r.status.as_u16()}) }
}

/// Listen for the run's permission prompts and relay each to the page.
/// Live text goes to the page at most this often.
const LIVE_TEXT_EVERY: Duration = Duration::from_millis(100);

/// The text the agent is writing, on its way to the page. Each update holds the
/// whole text block so far, so only the newest one waiting matters; none is stored.
#[derive(Debug, Default)]
struct LiveText {
    pending: Option<String>,
    /// When to send `pending`.
    due: Option<tokio::time::Instant>,
    sent_at: Option<tokio::time::Instant>,
    /// What the page shows now.
    shown: String,
    /// The control plane takes no live text.
    off: bool,
}

impl LiveText {
    /// Keep a live text update for later, or put any other event in `batch`.
    fn route(&mut self, ev: NewEvent, batch: &mut Vec<NewEvent>, now: tokio::time::Instant) {
        if ev.kind != LIVE_TEXT {
            if ev.kind == "assistant_text" {
                // The final message replaces the live text on the page.
                self.pending = None;
                self.due = None;
                self.shown.clear();
            }
            batch.push(ev);
            return;
        }
        let text = ev.payload.get("text").and_then(|t| t.as_str()).unwrap_or_default();
        if self.off || text == self.shown {
            self.pending = None;
            self.due = None;
            return;
        }
        self.pending = Some(text.to_string());
        let sent_at = self.sent_at;
        self.due.get_or_insert_with(|| sent_at.map_or(now, |t| (t + LIVE_TEXT_EVERY).max(now)));
    }

    /// The update to send now.
    fn take(&mut self, now: tokio::time::Instant) -> Option<String> {
        self.due = None;
        let text = self.pending.take()?;
        self.sent_at = Some(now);
        self.shown = text.clone();
        Some(text)
    }
}

/// `enforcing`: the org enforces its policies, so a call that can't be checked is refused.
fn start_approvals(client: &ControlClient, cfg: &WorkerConfig, run_id: Uuid, stop: &watch::Sender<bool>, workdir: &Path, enforcing: bool) -> Result<Bridge> {
    anyhow::ensure!(cfg.approval_exe.is_some(), "this worker does not know its own executable");
    let (client, timeout, stop) = (client.clone(), cfg.approval_timeout, stop.subscribe());
    let workdir = workdir.to_string_lossy().to_string();
    let bridge = Bridge::start(approval::socket_dir(run_id), move |ask| {
        let (client, stop, workdir) = (client.clone(), stop.clone(), workdir.clone());
        async move {
            if ask.kind.as_deref() == Some(approval::POLICY_KIND) {
                approval::check_policy(&client, run_id, &ask, Some(&workdir), timeout, enforcing, stop).await
            } else {
                approval::ask_page(&client, run_id, &ask, timeout, stop).await
            }
        }
    })
    .context("listening for permission prompts")?;
    Ok(bridge)
}

/// A restore run: put the thread's worktree back to `run.restore_to`. The
/// restore is snapshotted and diffed like any turn, so it can itself be undone.
async fn run_restore(client: &ControlClient, run: &Run, root_id: Uuid, cwd: &Path, in_worktree: bool) -> Result<String> {
    if !in_worktree {
        anyhow::bail!("refusing to restore files outside the task's own worktree");
    }
    let target = run.restore_to.clone().filter(|c| snapshot::is_commit_id(c)).context("restore run without a snapshot to restore")?;
    let before = diff::point(cwd).await?;
    let base = diff::thread_base(cwd, root_id, &before).await;
    let before_commit = snapshot::keep(cwd, &before.tree, &snapshot::ref_name(root_id, run.id, "before")).await?;
    snapshot::restore(cwd, &target).await.context("restoring the snapshot")?;
    let after = diff::snapshot(cwd).await?;
    let after_commit = snapshot::keep(cwd, &after, &snapshot::ref_name(root_id, run.id, "after")).await?;
    let mut events = vec![NewEvent { kind: "snapshot".into(), payload: json!({"before": before_commit, "after": after_commit, "before_tree": before.tree}) }];
    if let Some(payload) = diff::diff_event(cwd, base.as_ref(), &before, &after).await {
        events.push(NewEvent { kind: "diff".into(), payload });
    }
    events.push(NewEvent { kind: "restored".into(), payload: json!({"to": target}) });
    client.post_events(run.id, events).await?;
    Ok(target)
}

/// A handoff run: push the files after a message to a branch on `origin` for a
/// fork on another machine (`context` names the fork), unless they hold secrets.
async fn run_handoff(client: &ControlClient, run: &Run, repo: &Path) -> Result<String> {
    let fork: Uuid = run.context.as_deref().and_then(|c| c.trim().parse().ok()).context("handoff run without a fork to send the files to")?;
    let snap = run.fork_commit.as_deref().context("handoff run without a snapshot to send")?;
    let branch = handoff::send(repo, snap, fork).await?;
    client.post_events(run.id, vec![NewEvent { kind: "handoff".into(), payload: json!({"branch": branch, "commit": snap, "fork": fork}) }]).await?;
    Ok(branch)
}

/// A pull request run: commit and push the thread's branch (but files left out),
/// open a pull request for it (or find the open one), and tell the control plane about it.
async fn run_pr(client: &ControlClient, cfg: &WorkerConfig, run: &Run, root_id: Uuid, cwd: &Path, branch: Option<&str>) -> Result<sidefleet_core::PullRequest> {
    let branch = branch.context("this task has no branch of its own to open a pull request from")?;
    let req = sidefleet_core::PrRequest::parse(run.context.as_deref().unwrap_or(""));
    if req.write {
        let _ = client.post_events(run.id, vec![NewEvent { kind: "activity".into(), payload: json!({"text": "Writing the title and description"}) }]).await;
    }
    let writer = crate::pr_text::Writer { agent: run.agent, claude_bin: &cfg.claude_bin, codex_bin: &cfg.codex_bin };
    let o = crate::pr::open(cwd, branch, &req, Some(&writer)).await?;
    client.report_prs(vec![PrReport { thread: root_id, pr: o.pr.clone() }]).await?;
    let payload = json!({
        "url": o.pr.url, "number": o.pr.number, "state": o.pr.state, "opened": o.opened, "branch": o.branch,
        "written": o.written, "draft": o.pr.draft || (o.opened && req.draft), "kept_out": o.kept_out, "already_pushed": o.already_pushed,
    });
    client.post_events(run.id, vec![NewEvent { kind: "pull_request".into(), payload }]).await?;
    Ok(o.pr)
}

/// A merge run: merge the thread's pull request on GitHub and tell the control plane.
async fn run_merge(client: &ControlClient, run: &Run, root_id: Uuid, cwd: &Path, branch: Option<&str>) -> Result<sidefleet_core::PullRequest> {
    let branch = branch.context("this task has no branch of its own")?;
    let req: sidefleet_core::MergeRequest = serde_json::from_str(run.context.as_deref().unwrap_or("")).context("merge run without a pull request to merge")?;
    let m = crate::pr::merge(cwd, branch, &req).await?;
    client.report_prs(vec![PrReport { thread: root_id, pr: m.pr.clone() }]).await?;
    let payload = json!({"url": m.pr.url, "number": m.pr.number, "state": m.pr.state, "method": req.method, "left_behind": m.left_behind});
    client.post_events(run.id, vec![NewEvent { kind: "merged".into(), payload }]).await?;
    Ok(m.pr)
}

/// An integrate run (rooms): merge the thread's branch into the room branch named
/// in `context`, on `origin`, and say what changed there.
async fn run_integrate(client: &ControlClient, run: &Run, cwd: &Path, branch: Option<&str>) -> Result<crate::integrate::Integrated, crate::integrate::Failure> {
    let branch = branch.context("this task has no branch of its own to add to the room")?;
    let room = run.context.as_deref().map(str::trim).filter(|r| !r.is_empty()).context("integrate run without a room branch")?;
    let i = crate::integrate::integrate(cwd, branch, room, &run.task).await?;
    let payload = json!({"branch": i.branch, "commit": i.commit, "files": i.files, "from": branch});
    if let Err(e) = client.post_events(run.id, vec![NewEvent { kind: "integrated".into(), payload }]).await {
        tracing::warn!(error = %e, "posting the integrated event failed");
    }
    Ok(i)
}

/// Look at open pull requests again and report the ones that changed state.
async fn check_prs(client: ControlClient, dir: PathBuf, checks: Vec<PrCheck>) {
    let mut reports = Vec::new();
    for c in checks {
        match crate::pr::view(&dir, &c.url).await {
            Ok(Some(pr)) => reports.push(PrReport { thread: c.thread, pr }),
            Ok(None) => {}
            Err(e) => tracing::debug!(url = %c.url, error = %format!("{e:#}"), "checking a pull request failed"),
        }
    }
    if !reports.is_empty() {
        if let Err(e) = client.report_prs(reports).await {
            tracing::warn!(error = %e, "reporting pull requests failed");
        }
    }
}

async fn report_finish(
    client: &ControlClient,
    active: &ActiveRuns,
    run_id: Uuid,
    status: RunStatus,
    result: serde_json::Value,
    usage_limit: Option<sidefleet_core::UsageLimit>,
    signed_out: Option<String>,
) {
    // Done with its worktree, so Clean up can take it as soon as the page shows the outcome.
    // The run stays in the heartbeat's list until it is reaped, so the control plane never
    // takes it for one lost in a restart.
    if let Some((_, _, root)) = active.lock().await.get_mut(&run_id) {
        *root = None;
    }
    let mut backoff = Backoff::new(Duration::from_secs(30));
    for attempt in 1..=10 {
        match client.finish(run_id, status, Some(result.clone()), usage_limit.clone(), signed_out.clone()).await {
            Ok(r) => {
                tracing::info!(run_id = %run_id, status = r.status.as_str(), "run finished");
                return;
            }
            Err(e) => {
                let wait = backoff.next_delay();
                tracing::warn!(error = %e, attempt, retry_in = ?wait, "finish failed");
                tokio::time::sleep(wait).await;
            }
        }
    }
    tracing::error!(run_id = %run_id, "giving up reporting the run outcome");
}

pub fn default_worker_id() -> String {
    let host = gethostname::gethostname().to_string_lossy().to_string();
    let host = host.trim_end_matches(".local").to_string();
    if host.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        host
    }
}


async fn refresh_openrouter_budget_capability(
    caps: &mut Capabilities,
    budget_dir: &Path,
    or_client: Option<&crate::openrouter::OpenRouterClient>,
) -> bool {
    let policy = match crate::budget::BudgetPolicy::load(budget_dir) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "failed to load budget-policy.json");
            return false;
        }
    };
    let has_key = matches!(crate::budget::load_management_key(budget_dir), Ok(Some(_)));
    let enabled = policy.enabled && has_key && caps.agents.opencode.is_some();
    let models = if enabled {
        if let Some(c) = or_client {
            c.list_coding_models().await.unwrap_or_default()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    caps.openrouter_budget = if has_key || policy.enabled {
        Some(sidefleet_core::OpenRouterBudgetCapability {
            enabled,
            max_budget_usd: policy.max_budget_usd,
            max_daily_spend_usd: policy.max_daily_spend_usd,
            models,
        })
    } else {
        None
    };
    enabled
}

fn handle_budget_jobs(
    client: ControlClient,
    budget_dir: PathBuf,
    ledger: crate::budget::BudgetLedger,
    or_client: Option<crate::openrouter::OpenRouterClient>,
    jobs: Vec<sidefleet_core::BudgetJob>,
) {
    tokio::spawn(async move {
        for job in jobs {
            match job {
                sidefleet_core::BudgetJob::Prepare {
                    budget_id,
                    cap_micros,
                    entry_cap_micros,
                    entry_slots_total,
                    judge_cap_micros,
                    judge_slots_total,
                    expires_at,
                } => {
                    if let Err(e) = ledger.prepare_and_reserve(
                        budget_id,
                        cap_micros,
                        entry_cap_micros,
                        entry_slots_total,
                        judge_cap_micros,
                        judge_slots_total,
                        expires_at,
                    ) {
                        let _ = client.budget_prepared(budget_id, None, Some(e.to_string())).await;
                        continue;
                    }
                    let mgmt = match crate::budget::load_management_key(&budget_dir) {
                        Ok(Some(k)) => k,
                        Ok(None) => {
                            let _ = ledger.release_budget(budget_id, 0);
                            let _ = client
                                .budget_prepared(budget_id, None, Some("OpenRouter management key missing on worker".into()))
                                .await;
                            continue;
                        }
                        Err(e) => {
                            let _ = ledger.release_budget(budget_id, 0);
                            let _ = client.budget_prepared(budget_id, None, Some(e.to_string())).await;
                            continue;
                        }
                    };
                    let Some(or_c) = or_client.as_ref() else {
                        let _ = ledger.release_budget(budget_id, 0);
                        let _ = client
                            .budget_prepared(budget_id, None, Some("OpenRouter client unavailable".into()))
                            .await;
                        continue;
                    };
                    match or_c.get_credits(&mgmt).await {
                        Ok(balance_micros) => {
                            let _ = client.budget_prepared(budget_id, Some(balance_micros), None).await;
                        }
                        Err(e) => {
                            let _ = ledger.release_budget(budget_id, 0);
                            let _ = client.budget_prepared(budget_id, None, Some(e.to_string())).await;
                        }
                    }
                }
                sidefleet_core::BudgetJob::Confirm {
                    budget_id,
                    cap_micros,
                    entry_cap_micros,
                    entry_slots_total,
                    judge_cap_micros,
                    judge_slots_total,
                } => {
                    match ledger.mark_confirmed(
                        budget_id,
                        cap_micros,
                        entry_cap_micros,
                        entry_slots_total,
                        judge_cap_micros,
                        judge_slots_total,
                    ) {
                        Ok(()) => {
                            let _ = client.budget_synced(budget_id, sidefleet_core::BudgetStatus::Ready).await;
                        }
                        Err(e) => {
                            tracing::warn!(budget = %budget_id, error = %e, "failed to confirm/re-reserve budget locally");
                        }
                    }
                }
                sidefleet_core::BudgetJob::Release { budget_id, status, spent_micros } => {
                    let _ = ledger.release_budget(budget_id, spent_micros);
                    let _ = client.budget_synced(budget_id, status).await;
                }
            }
        }
    });
}

/// Best-effort flush of any pending OpenRouter key revocations on shutdown (up to `timeout`).
pub async fn flush_pending_key_revocations(timeout: Duration) {
    let dir = crate::budget::config_dir();
    let Ok(Some(mgmt)) = crate::budget::load_management_key(&dir) else { return };
    let Ok(or_c) = crate::openrouter::OpenRouterClient::default_client() else { return };
    let budget_ledger = crate::budget::BudgetLedger::new(dir.clone());
    let ledger = crate::budget::KeyLedger::new(dir);
    let _ = tokio::time::timeout(timeout, async move {
        if let Ok(entries) = ledger.list() {
            for e in entries {
                if e.revoked {
                    continue;
                }
                if let Some(hash) = &e.key_hash {
                    let usage = match e.usage_micros {
                        Some(u) => Some(u),
                        None => or_c.get_key_usage(&mgmt, hash).await.ok().map(|u| u.usage_micros),
                    };
                    if let Some(u) = usage {
                        let _ = budget_ledger.record_billed_spend(e.budget_id, hash, u);
                        let _ = ledger.mark_revoking(&e.key_name, Some(u), false, e.spend_reported);
                        if or_c.delete_key(&mgmt, hash).await.is_ok() {
                            let _ = ledger.mark_revoking(&e.key_name, Some(u), true, e.spend_reported);
                            if e.spend_reported {
                                let _ = ledger.remove_by_name(&e.key_name);
                            }
                        }
                    }
                }
            }
        }
    })
    .await;
}

/// Retry usage reads, OpenRouter key revocations, and server spend reports for any non-active
/// entries remaining in `openrouter-keys.json`. Keeps entries until usage is read, key is revoked,
/// and the control plane acknowledges the spend.
async fn flush_unsettled_budget_keys(
    or_c: &crate::openrouter::OpenRouterClient,
    mgmt: &sidefleet_core::SecretString,
    budget_ledger: &crate::budget::BudgetLedger,
    key_ledger: &crate::budget::KeyLedger,
    client: &ControlClient,
    worker_id: &str,
    active_runs: &std::collections::HashSet<Uuid>,
) {
    let Ok(entries) = key_ledger.list() else { return };
    for e in entries {
        if active_runs.contains(&e.run_id) {
            continue;
        }
        let Some(hash) = e.key_hash.as_deref() else { continue };
        let usage_micros = match e.usage_micros {
            Some(u) => u,
            None => match or_c.get_key_usage(mgmt, hash).await {
                Ok(u) => {
                    let micros = u.usage_micros;
                    let _ = key_ledger.mark_revoking(&e.key_name, Some(micros), e.revoked, e.spend_reported);
                    micros
                }
                Err(err) => {
                    tracing::warn!(key = %e.key_name, error = %err, "periodic OpenRouter usage read failed; will retry");
                    continue;
                }
            },
        };
        let _ = budget_ledger.record_billed_spend_for_key(e.budget_id, Some(&e.key_name), hash, usage_micros);

        let mut revoked = e.revoked;
        if !revoked {
            match or_c.delete_key(mgmt, hash).await {
                Ok(()) => {
                    revoked = true;
                    let _ = key_ledger.mark_revoking(&e.key_name, Some(usage_micros), true, e.spend_reported);
                }
                Err(err) => {
                    tracing::warn!(key = %e.key_name, error = %err, "periodic OpenRouter key revoke failed; will retry");
                }
            }
        }

        let mut spend_reported = e.spend_reported;
        if !spend_reported {
            let req = sidefleet_core::BudgetSpendRequest {
                worker_id: worker_id.to_string(),
                budget_id: e.budget_id,
                key_hash: hash.to_string(),
                key_name: e.key_name.clone(),
                limit_micros: e.limit_micros,
                billed_micros: usage_micros,
                revoked,
            };
            if client.report_budget_spend(e.run_id, &req).await.is_ok() {
                spend_reported = true;
                let _ = key_ledger.mark_revoking(&e.key_name, Some(usage_micros), revoked, true);
            }
        }

        if revoked && spend_reported {
            let _ = key_ledger.remove_by_name(&e.key_name);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::{resolve_repo, LiveText, LIVE_TEXT_EVERY};
    use sidefleet_core::{NewEvent, RepoInfo, LIVE_TEXT};
    use serde_json::json;
    use std::path::PathBuf;
    use tokio::time::Instant;

    fn live(text: &str) -> NewEvent {
        NewEvent { kind: LIVE_TEXT.into(), payload: json!({"text": text}) }
    }

    /// A run the control plane already ended, that ignores Stop the way one stuck
    /// before its agent starts does, or one whose agent is: it is cut off, freeing its slot.
    #[tokio::test]
    async fn a_run_the_control_plane_ended_is_cut_off_when_it_ignores_stop() {
        use super::{end_finished_run, Running, RunningMap, Slot};
        use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};
        use std::time::Duration;
        use tokio::sync::{mpsc, watch, Semaphore};

        let permits = Arc::new(Semaphore::new(1));
        let active = Arc::new(AtomicUsize::new(1));
        let (done_tx, mut done_rx) = mpsc::unbounded_channel();
        let running: RunningMap = Arc::default();
        let id = uuid::Uuid::new_v4();
        let slot = Slot { id, active_count: active.clone(), done_tx, running: running.clone(), _permit: permits.clone().try_acquire_owned().unwrap() };
        let (stop, mut stopped) = watch::channel(false);
        let task = tokio::spawn(async move {
            let _slot = slot;
            tokio::time::sleep(Duration::from_secs(3600)).await;
        });
        running.lock().unwrap().insert(id, Running { stop, task: task.abort_handle(), ending: false });

        end_finished_run(&running, id, Duration::from_millis(50));
        end_finished_run(&running, id, Duration::from_millis(50));
        stopped.changed().await.unwrap();
        assert!(*stopped.borrow(), "asked to stop first");
        assert_eq!(tokio::time::timeout(Duration::from_secs(2), done_rx.recv()).await.unwrap(), Some(id));
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(active.load(Ordering::Relaxed), 0);
        assert!(running.lock().unwrap().is_empty());
        assert!(permits.try_acquire().is_ok(), "the slot is free again");
        assert!(done_rx.try_recv().is_err(), "ended once");
    }

    #[test]
    fn live_text_is_coalesced_and_never_batched_for_storage() {
        let mut l = LiveText::default();
        let mut batch = Vec::new();
        let t0 = Instant::now();
        l.route(live("Hello "), &mut batch, t0);
        assert_eq!(l.due, Some(t0), "the first update goes out at once");
        assert_eq!(l.take(t0).as_deref(), Some("Hello "));
        // Updates within the interval replace each other; the newest goes when it is up.
        l.route(live("Hello there "), &mut batch, t0);
        l.route(NewEvent { kind: "stderr".into(), payload: json!({"text": "warn"}) }, &mut batch, t0);
        l.route(live("Hello there friend "), &mut batch, t0);
        assert_eq!(l.due, Some(t0 + LIVE_TEXT_EVERY));
        assert_eq!(l.take(t0 + LIVE_TEXT_EVERY).as_deref(), Some("Hello there friend "));
        assert_eq!(l.take(t0 + LIVE_TEXT_EVERY), None);
        // The final message drops what was waiting, and the page needs no clearing after it.
        l.route(live("Hello there friend, how "), &mut batch, t0);
        l.route(NewEvent { kind: "assistant_text".into(), payload: json!({"text": "Hello there friend, how are you?"}) }, &mut batch, t0);
        assert_eq!((l.pending.as_deref(), l.due), (None, None));
        l.route(live(""), &mut batch, t0);
        assert_eq!((l.pending.as_deref(), l.due), (None, None));
        let kinds: Vec<&str> = batch.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["stderr", "assistant_text"]);
        // A control plane without live text is asked no more.
        l.off = true;
        l.route(live("Next "), &mut batch, t0);
        assert_eq!(l.due, None);
    }

    fn r(name: &str, id: &str) -> RepoInfo {
        RepoInfo { name: name.into(), path: format!("/home/u/{name}"), id: id.into(), commands: vec![], last_commit_at: None }
    }

    #[test]
    fn resolves_by_path_name_then_identity() {
        let id = "github.com/foodaka/side-fleet";
        let repos = vec![r("code/side-fleet-old-copy", id), r("code/side-fleet", id), r("scratch", "scratch")];
        // exact path name (tasks from before identities existed)
        assert_eq!(resolve_repo(&repos, "code/side-fleet-old-copy"), Some(PathBuf::from("/home/u/code/side-fleet-old-copy")));
        // identity: prefer the clone whose folder is named after the project
        assert_eq!(resolve_repo(&repos, id), Some(PathBuf::from("/home/u/code/side-fleet")));
        assert_eq!(resolve_repo(&repos, "scratch"), Some(PathBuf::from("/home/u/scratch")));
        assert_eq!(resolve_repo(&repos, "github.com/someone/else"), None);
    }

    async fn sh(dir: &std::path::Path, args: &[&str]) -> String {
        crate::checkpoint::git(dir, args, None).await.unwrap()
    }

    async fn commit(dir: &std::path::Path, msg: &str) -> String {
        sh(dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", msg]).await;
        sh(dir, &["rev-parse", "HEAD"]).await
    }

    /// A clone of `origin` whose main is one commit behind it.
    async fn stale_clone(tmp: &std::path::Path) -> (PathBuf, String) {
        let origin = tmp.join("origin");
        sh(tmp, &["init", "--quiet", "-b", "main", origin.to_str().unwrap()]).await;
        commit(&origin, "one").await;
        let repo = tmp.join("repo");
        sh(tmp, &["clone", "--quiet", origin.to_str().unwrap(), repo.to_str().unwrap()]).await;
        let latest = commit(&origin, "two").await;
        (repo, latest)
    }

    #[tokio::test]
    async fn new_task_starts_from_the_latest_default_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let (repo, latest) = stale_clone(tmp.path()).await;
        let wt = super::prepare_worktree(&repo, "r", uuid::Uuid::new_v4(), &tmp.path().join("wts"), None, None).await.unwrap();
        let from = wt.from.expect("started from origin");
        assert_eq!((from.reference.as_str(), from.commit.as_str()), ("origin/main", latest.as_str()));
        assert_eq!(sh(&wt.path, &["rev-parse", "HEAD"]).await, latest);
    }

    #[tokio::test]
    async fn unpushed_local_commits_keep_the_task_on_head() {
        let tmp = tempfile::tempdir().unwrap();
        let (repo, _) = stale_clone(tmp.path()).await;
        let local = commit(&repo, "mine").await;
        let wt = super::prepare_worktree(&repo, "r", uuid::Uuid::new_v4(), &tmp.path().join("wts"), None, None).await.unwrap();
        assert!(wt.from.is_none());
        assert_eq!(sh(&wt.path, &["rev-parse", "HEAD"]).await, local);
    }

    #[tokio::test]
    async fn no_remote_keeps_the_task_on_head() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        sh(tmp.path(), &["init", "--quiet", "-b", "main", repo.to_str().unwrap()]).await;
        let head = commit(&repo, "one").await;
        let wt = super::prepare_worktree(&repo, "r", uuid::Uuid::new_v4(), &tmp.path().join("wts"), None, None).await.unwrap();
        assert!(wt.from.is_none());
        assert_eq!(sh(&wt.path, &["rev-parse", "HEAD"]).await, head);
    }

    /// The person's saved Claude Code permissions follow the task into its worktree,
    /// but only while git ignores them, so they are never committed.
    #[tokio::test]
    async fn local_claude_settings_follow_the_task_when_ignored() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        sh(tmp.path(), &["init", "--quiet", "-b", "main", repo.to_str().unwrap()]).await;
        // Claude Code adds the file to the global ignore list; leave that out here.
        sh(&repo, &["config", "core.excludesFile", "/dev/null"]).await;
        std::fs::create_dir_all(repo.join(".claude")).unwrap();
        let rules = r#"{"permissions":{"allow":["Bash(git fetch:*)","mcp__linear"]}}"#;
        std::fs::write(repo.join(".claude/settings.local.json"), rules).unwrap();
        commit(&repo, "one").await;
        let wts = tmp.path().join("wts");

        // Not ignored: left behind.
        let wt = super::prepare_worktree(&repo, "r", uuid::Uuid::new_v4(), &wts, None, None).await.unwrap();
        assert!(!wt.path.join(".claude/settings.local.json").exists());

        std::fs::write(repo.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
        sh(&repo, &["add", ".gitignore"]).await;
        commit(&repo, "ignore").await;
        let id = uuid::Uuid::new_v4();
        let wt = super::prepare_worktree(&repo, "r", id, &wts, None, None).await.unwrap();
        let copied = wt.path.join(".claude/settings.local.json");
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), rules);
        assert_eq!(sh(&wt.path, &["status", "--porcelain"]).await, "");

        // A follow-up keeps what the agent saved in the worktree.
        std::fs::write(&copied, "{}").unwrap();
        super::prepare_worktree(&repo, "r", id, &wts, None, None).await.unwrap();
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), "{}");
    }

    #[tokio::test]
    async fn reusing_a_worktree_reports_the_checked_out_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        sh(tmp.path(), &["init", "--quiet", "-b", "main", repo.to_str().unwrap()]).await;
        commit(&repo, "one").await;
        let wts = tmp.path().join("wts");
        let id = uuid::Uuid::new_v4();

        let wt = super::prepare_worktree(&repo, "r", id, &wts, None, None).await.unwrap();
        assert_eq!(wt.branch, super::task_branch(id));

        sh(&wt.path, &["checkout", "--quiet", "-b", "feat/public-qr-sheet"]).await;
        let reused = super::prepare_worktree(&repo, "r", id, &wts, None, None).await.unwrap();
        assert_eq!(reused.branch, "feat/public-qr-sheet");
    }
}
