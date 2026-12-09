//! Pull requests. A `pr` run commits what is left in the thread's worktree (but
//! files the page left out), pushes its `sidefleet/...` branch to `origin` and
//! opens a pull request with the GitHub CLI (`gh`), signed in as whoever runs this
//! worker, titled and described by the thread's agent when asked. A `merge` run
//! merges it. Open pull
//! requests are looked at again now and then, so the page shows when one is
//! merged or closed.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use sidefleet_core::{AuthoredPr, FailedCheck, MergeRequest, PrChecks, PrRequest, PullRequest};

use crate::checkpoint::{commit_staged, git, is_task_branch, PUSH_TIMEOUT};
use crate::pr_text::Writer;

const GH_TIMEOUT: Duration = Duration::from_secs(60);

/// The fields `view` asks `gh pr view` for.
const VIEW_FIELDS: &str = "number,url,state,title,baseRefName,isDraft,reviewDecision,mergeable,statusCheckRollup";

/// What `gh pr view --json VIEW_FIELDS` prints.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPr {
    number: i64,
    url: String,
    state: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    is_draft: bool,
    /// `APPROVED`, `CHANGES_REQUESTED`, `REVIEW_REQUIRED` or empty.
    #[serde(default)]
    review_decision: Option<String>,
    /// `MERGEABLE`, `CONFLICTING` or `UNKNOWN` (still working it out).
    #[serde(default)]
    mergeable: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<GhCheck>>,
}

/// A check run (GitHub Actions and apps) or a commit status (older integrations).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhCheck {
    /// Check runs: `QUEUED`, `IN_PROGRESS`, `COMPLETED`…
    #[serde(default)]
    status: Option<String>,
    /// Check runs, once completed: `SUCCESS`, `FAILURE`, `NEUTRAL`, `SKIPPED`, `CANCELLED`…
    #[serde(default)]
    conclusion: Option<String>,
    /// Commit statuses: `SUCCESS`, `PENDING`, `FAILURE`, `ERROR`, `EXPECTED`.
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    details_url: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
}

enum Outcome {
    Passed,
    Failed,
    Pending,
    /// Skipped or neutral: neither here nor there, so not counted.
    Ignored,
}

impl GhCheck {
    fn outcome(&self) -> Outcome {
        let up = |s: &Option<String>| s.as_deref().unwrap_or("").to_ascii_uppercase();
        if self.state.is_some() {
            return match up(&self.state).as_str() {
                "SUCCESS" => Outcome::Passed,
                "FAILURE" | "ERROR" => Outcome::Failed,
                _ => Outcome::Pending,
            };
        }
        if up(&self.status) != "COMPLETED" {
            return Outcome::Pending;
        }
        match up(&self.conclusion).as_str() {
            "SUCCESS" => Outcome::Passed,
            "NEUTRAL" | "SKIPPED" | "STALE" => Outcome::Ignored,
            _ => Outcome::Failed,
        }
    }
}

fn checks(rollup: Vec<GhCheck>) -> Option<PrChecks> {
    let mut c = PrChecks::default();
    for check in rollup {
        match check.outcome() {
            Outcome::Passed => c.passed += 1,
            Outcome::Pending => c.pending += 1,
            Outcome::Ignored => {}
            Outcome::Failed => {
                c.failed += 1;
                if c.failing.len() < 5 {
                    let name = check.name.or(check.context).unwrap_or_else(|| "A check".into());
                    c.failing.push(FailedCheck { name, url: check.details_url.or(check.target_url).filter(|u| !u.is_empty()) });
                }
            }
        }
    }
    (c.passed + c.failed + c.pending > 0).then_some(c)
}

impl From<GhPr> for PullRequest {
    fn from(p: GhPr) -> Self {
        let review = match p.review_decision.as_deref() {
            Some("APPROVED") => Some("approved"),
            Some("CHANGES_REQUESTED") => Some("changes_requested"),
            Some("REVIEW_REQUIRED") => Some("review_required"),
            _ => None,
        };
        PullRequest {
            url: p.url,
            number: p.number,
            state: p.state.to_ascii_lowercase(),
            title: Some(p.title).filter(|t| !t.is_empty()),
            base: Some(p.base_ref_name).filter(|b| !b.is_empty()),
            draft: p.is_draft,
            review: review.map(str::to_string),
            conflicts: p.mergeable.as_deref() == Some("CONFLICTING"),
            checks: p.status_check_rollup.and_then(checks),
        }
    }
}

/// What `open` did.
#[derive(Debug)]
pub struct Opened {
    pub pr: PullRequest,
    /// The branch that was pushed and used as the pull request's head.
    pub branch: String,
    /// This call opened it (rather than pushing to the open one).
    pub opened: bool,
    /// The agent wrote its title and description.
    pub written: bool,
    /// Files asked to be left out that are still only in the worktree.
    pub kept_out: Vec<String>,
    /// Files asked to be left out that the branch already had, so they're in it anyway.
    pub already_pushed: Vec<String>,
}

/// Branches a pull request run must never push directly to.
fn is_protected_branch(name: &str) -> bool {
    matches!(name, "main" | "master") || name.starts_with("release/")
}

/// A local branch name safe to pass as a git refspec and `--head` argument.
fn is_safe_branch_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains(':')
        && !name.contains("..")
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Push `branch` (checked out in the task's worktree) to `origin`.
async fn push_pr_branch(worktree: &Path, branch: &str) -> Result<()> {
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    git(worktree, &["push", "--no-verify", "--quiet", "--", "origin", &refspec], Some(PUSH_TIMEOUT)).await?;
    Ok(())
}

/// Commit the thread's changes (but the files `req` leaves out), push the worktree's
/// branch to `origin` and open a pull request for it, or push to the one already open.
/// `branch` is the thread's original `sidefleet/...` task branch; if the agent switched
/// the worktree to another branch, that branch is pushed instead as long as it isn't
/// the default or a protected branch, a room branch, or a detached HEAD.
/// A new one gets the title and description `req` gives, else ones `writer` writes,
/// else the task's.
pub async fn open(worktree: &Path, branch: &str, req: &PrRequest, writer: Option<&Writer<'_>>) -> Result<Opened> {
    if !is_task_branch(branch) {
        anyhow::bail!("{branch} is not a sidefleet task branch; not pushing it");
    }
    let head = git(worktree, &["symbolic-ref", "--quiet", "--short", "HEAD"], None).await.unwrap_or_default();
    if head.is_empty() {
        anyhow::bail!("the worktree is on a detached HEAD instead of {branch}; not pushing");
    }
    let base = git(worktree, &["rev-parse", "--abbrev-ref", "origin/HEAD"], None).await.ok().and_then(|b| b.strip_prefix("origin/").map(str::to_string));
    if base.as_deref() == Some(head.as_str()) || is_protected_branch(&head) {
        anyhow::bail!("the worktree is on {head}, which is a protected or default branch; not pushing");
    }
    if head != branch && crate::integrate::is_room_branch(&head) {
        anyhow::bail!("the worktree is on room branch {head}; not pushing");
    }
    if !is_safe_branch_name(&head) {
        anyhow::bail!("the worktree is on {head}, which cannot be pushed safely; not pushing");
    }
    let target = head.as_str();

    let existing = view(worktree, target).await?.filter(|p| p.state != "closed");
    if existing.is_none() && target != branch {
        if let Some(other) = view(worktree, branch).await?.filter(|p| p.state == "open") {
            anyhow::bail!(
                "pull request #{} is already open on {branch}, but the worktree is on {target}; switch back to {branch} to push to it",
                other.number
            );
        }
    }

    // Stage everything, then take back what's left out.
    git(worktree, &["add", "-A"], None).await?;
    let specs: Vec<String> = req.exclude.iter().filter(|p| !p.is_empty()).map(|p| format!(":(literal){p}")).collect();
    let mut kept_out = Vec::new();
    if !specs.is_empty() {
        for chunk in specs.chunks(100) {
            let mut args = vec!["reset", "--quiet", "--"];
            args.extend(chunk.iter().map(String::as_str));
            // An unborn HEAD can't be reset to; there's nothing committed to keep out then either.
            let _ = git(worktree, &args, None).await;
        }
        for chunk in specs.chunks(100) {
            let mut args = vec!["status", "--porcelain", "--untracked-files=all", "--"];
            args.extend(chunk.iter().map(String::as_str));
            let out = git(worktree, &args, None).await.unwrap_or_default();
            kept_out.extend(out.lines().filter_map(|l| l.get(3..)).map(|p| p.trim_matches('"').to_string()));
        }
    }

    let merge_base = match &base {
        Some(b) => git(worktree, &["merge-base", &format!("origin/{b}"), "HEAD"], None).await.ok(),
        None => None,
    };
    let mut already_pushed = Vec::new();
    if let (Some(mb), false) = (&merge_base, specs.is_empty()) {
        for chunk in specs.chunks(100) {
            let range = format!("{mb}..HEAD");
            let mut args = vec!["diff", "--name-only", range.as_str(), "--"];
            args.extend(chunk.iter().map(String::as_str));
            already_pushed.extend(git(worktree, &args, None).await.unwrap_or_default().lines().map(str::to_string));
        }
    }

    let fallback_title = if req.fallback_title.trim().is_empty() { "Changes from Sidefleet" } else { req.fallback_title.trim() };
    let given_title = req.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let mut written = false;
    let (title, body) = if existing.is_some() {
        (String::new(), String::new())
    } else if let Some(t) = given_title {
        (t.to_string(), req.body.clone().unwrap_or_else(|| req.fallback_body.clone()))
    } else if let (true, Some(w), Some(mb)) = (req.write, writer, &merge_base) {
        let wrote = match crate::pr_text::material(worktree, mb, &req.messages).await {
            Ok(m) => crate::pr_text::write(w, worktree, &m).await,
            Err(e) => Err(e),
        };
        match wrote {
            Ok((t, b)) => {
                written = true;
                (t, req.body.clone().unwrap_or(format!("{b}\n\nOpened from Sidefleet.")))
            }
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "the agent couldn't write the pull request; using the task");
                (fallback_title.to_string(), req.body.clone().unwrap_or_else(|| req.fallback_body.clone()))
            }
        }
    } else {
        (fallback_title.to_string(), req.body.clone().unwrap_or_else(|| req.fallback_body.clone()))
    };

    // A new pull request's commit is named after it; one pushed to an open one, after the latest message.
    let message = match &existing {
        None => title.clone(),
        Some(_) => {
            let latest = req.messages.last().and_then(|m| m.lines().map(str::trim).find(|l| !l.is_empty())).unwrap_or(fallback_title);
            let latest: String = latest.chars().take(72).collect();
            format!("Update: {latest}")
        }
    };
    commit_staged(worktree, &message).await.context("committing the changes")?;
    push_pr_branch(worktree, target).await.context("pushing the branch")?;

    if let Some(pr) = existing {
        return Ok(Opened { pr, branch: target.to_string(), opened: false, written, kept_out, already_pushed });
    }
    let ahead = match &base {
        Some(b) => git(worktree, &["rev-list", "--count", &format!("origin/{b}..HEAD")], None).await.unwrap_or_default(),
        None => String::new(),
    };
    if ahead == "0" {
        anyhow::bail!("the branch has no commits that {} doesn't already have, so there is nothing to open a pull request for", base.as_deref().unwrap_or("the base branch"));
    }
    let mut args = vec!["pr", "create", "--head", target, "--title", title.as_str(), "--body", body.as_str()];
    if let Some(b) = &base {
        args.extend(["--base", b.as_str()]);
    }
    if req.draft {
        args.push("--draft");
    }
    gh(worktree, &args).await?;
    let pr = view(worktree, target).await?.context("gh opened the pull request but can't find it")?;
    Ok(Opened { pr, branch: target.to_string(), opened: true, written, kept_out, already_pushed })
}

/// What `merge` did.
#[derive(Debug)]
pub struct Merged {
    pub pr: PullRequest,
    /// Changed files in the worktree that weren't in the pull request, and stay behind.
    pub left_behind: usize,
}

/// Merge the thread's pull request on GitHub, as long as its last commit is the one
/// on `branch` here: what the page showed is what gets merged.
pub async fn merge(worktree: &Path, branch: &str, req: &MergeRequest) -> Result<Merged> {
    let method = match req.method.as_str() {
        "squash" => "--squash",
        "merge" => "--merge",
        "rebase" => "--rebase",
        m => anyhow::bail!("{m} isn't a way to merge; use squash, merge or rebase"),
    };
    #[derive(Deserialize)]
    struct Head {
        state: String,
        #[serde(rename = "headRefOid")]
        head: String,
    }
    let now: Head = serde_json::from_str(&gh(worktree, &["pr", "view", &req.url, "--json", "state,headRefOid"]).await?).context("reading gh's answer")?;
    if !now.state.eq_ignore_ascii_case("open") {
        anyhow::bail!("the pull request is {} already", now.state.to_ascii_lowercase());
    }
    let head = git(worktree, &["rev-parse", "HEAD"], None).await?;
    if head != now.head {
        anyhow::bail!("the pull request's last commit isn't the one on {branch} here; push the changes first (or pull what was added on GitHub), then merge");
    }
    gh(worktree, &["pr", "merge", &req.url, method, "--match-head-commit", &head]).await?;
    let pr = view(worktree, &req.url).await?.context("gh merged the pull request but can't find it")?;
    let left_behind = git(worktree, &["status", "--porcelain"], None).await.unwrap_or_default().lines().count();
    Ok(Merged { pr, left_behind })
}

/// The pull request for a branch (or a pull request URL), if there is one.
pub async fn view(dir: &Path, branch_or_url: &str) -> Result<Option<PullRequest>> {
    match gh(dir, &["pr", "view", branch_or_url, "--json", VIEW_FIELDS]).await {
        Ok(out) => Ok(Some(serde_json::from_str::<GhPr>(&out).context("reading gh's answer")?.into())),
        Err(e) if format!("{e:#}").contains("no pull requests found") => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether `branch`'s pull request was merged with `head` as its last commit. Anything
/// but a clear yes (no `gh`, offline, commits added since) is a no.
pub async fn merged_at(dir: &Path, branch: &str, head: &str) -> bool {
    #[derive(Deserialize)]
    struct Merged {
        state: String,
        #[serde(rename = "headRefOid")]
        head: String,
    }
    let Ok(out) = gh(dir, &["pr", "view", branch, "--json", "state,headRefOid"]).await else {
        return false;
    };
    serde_json::from_str::<Merged>(&out).is_ok_and(|p| p.state.eq_ignore_ascii_case("merged") && p.head == head)
}

/// Repos looked at for the Pull requests page, at most, and pull requests per repo.
const LIST_REPOS: usize = 40;
const LIST_PER_REPO: &str = "30";
const LIST_FIELDS: &str = "number,url,title,state,isDraft,additions,deletions,createdAt,updatedAt,headRefName,baseRefName,reviewDecision,statusCheckRollup,author";

/// What `gh pr list --json LIST_FIELDS` prints for each pull request.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhListed {
    number: i64,
    url: String,
    #[serde(default)]
    title: String,
    state: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    additions: i64,
    #[serde(default)]
    deletions: i64,
    #[serde(default)]
    created_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    updated_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    head_ref_name: String,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    review_decision: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<GhCheck>>,
    #[serde(default)]
    author: Option<GhAuthor>,
}

#[derive(Deserialize)]
struct GhAuthor {
    #[serde(default)]
    login: String,
}

fn review_of(decision: Option<&str>) -> Option<String> {
    match decision {
        Some("APPROVED") => Some("approved".into()),
        Some("CHANGES_REQUESTED") => Some("changes_requested".into()),
        Some("REVIEW_REQUIRED") => Some("review_required".into()),
        _ => None,
    }
}

/// `gh pr list`'s answer for `repo` (`owner/name`), as the page shows it.
fn read_listed(repo: &str, out: &str) -> Result<Vec<AuthoredPr>> {
    let listed: Vec<GhListed> = serde_json::from_str(out).context("reading gh's answer")?;
    Ok(listed
        .into_iter()
        .map(|p| AuthoredPr {
            url: p.url,
            number: p.number,
            repo: repo.to_string(),
            title: p.title,
            state: p.state.to_ascii_lowercase(),
            draft: p.is_draft,
            additions: p.additions,
            deletions: p.deletions,
            head: p.head_ref_name,
            base: p.base_ref_name,
            author: p.author.map(|a| a.login).unwrap_or_default(),
            created_at: p.created_at,
            updated_at: p.updated_at,
            review: review_of(p.review_decision.as_deref()),
            checks: p.status_check_rollup.and_then(checks),
        })
        .collect())
}

/// The pull requests this machine's GitHub user authored in the GitHub repos it has
/// checked out (open ones and the latest closed), and why it couldn't look, if it
/// couldn't at all.
pub async fn authored(repos: &[sidefleet_core::RepoInfo]) -> (Vec<AuthoredPr>, Option<String>) {
    let mut names: Vec<String> = repos.iter().filter_map(|r| r.id.strip_prefix("github.com/").map(str::to_string)).collect();
    names.sort();
    names.dedup();
    names.truncate(LIST_REPOS);
    if names.is_empty() {
        return (vec![], Some("none of this machine's checkouts is a GitHub repo".into()));
    }
    let dir = std::env::temp_dir();
    let mut set = tokio::task::JoinSet::new();
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
    for name in names {
        let (gate, dir) = (gate.clone(), dir.clone());
        set.spawn(async move {
            let _slot = gate.acquire_owned().await;
            let out = gh(&dir, &["pr", "list", "-R", &name, "--author", "@me", "--state", "all", "--limit", LIST_PER_REPO, "--json", LIST_FIELDS]).await;
            out.and_then(|o| read_listed(&name, &o))
        });
    }
    let (mut prs, mut errors, mut any_ok) = (Vec::new(), Vec::new(), false);
    while let Some(done) = set.join_next().await {
        match done {
            Ok(Ok(found)) => {
                any_ok = true;
                prs.extend(found);
            }
            Ok(Err(e)) => errors.push(format!("{e:#}")),
            Err(e) => errors.push(e.to_string()),
        }
    }
    // One repo it can't see (archived, no access) is no news; all of them failing is.
    let error = (!any_ok).then(|| errors.into_iter().next().unwrap_or_default());
    (prs, error)
}

/// `gh args` in `dir`, never prompting.
async fn gh(dir: &Path, args: &[&str]) -> Result<String> {
    let cmd = tokio::process::Command::new("gh")
        .args(args)
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = match tokio::time::timeout(GH_TIMEOUT, cmd).await {
        Err(_) => anyhow::bail!("gh {} timed out", args.first().copied().unwrap_or("")),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!("the GitHub CLI (gh) isn't installed on this machine; install it and run `gh auth login`")
        }
        Ok(r) => r.context("running gh")?,
    };
    if !out.status.success() {
        anyhow::bail!("gh {} failed: {}", args.iter().take(2).copied().collect::<Vec<_>>().join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    static PATH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Commits what's left (but what's left out), pushes the branch, asks `gh` (a stand-in
    /// here) to open it, pushes to it again, then merges it.
    #[tokio::test]
    async fn opens_a_pull_request_after_pushing_the_branch() {
        let _guard = PATH_LOCK.lock().await;
        let orig_path = std::env::var("PATH").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (origin, repo, wt, bin) = (tmp.path().join("origin.git"), tmp.path().join("repo"), tmp.path().join("wt"), tmp.path().join("bin"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let g = |dir: std::path::PathBuf, args: Vec<String>| async move { git(&dir, &args.iter().map(String::as_str).collect::<Vec<_>>(), None).await.unwrap() };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        g(tmp.path().into(), s(&["init", "--quiet", "--bare", origin.to_str().unwrap()])).await;
        g(repo.clone(), s(&["init", "--quiet", "-b", "main"])).await;
        g(repo.clone(), s(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "init"])).await;
        g(repo.clone(), s(&["remote", "add", "origin", origin.to_str().unwrap()])).await;
        g(repo.clone(), s(&["push", "--quiet", "origin", "main"])).await;
        g(repo.clone(), s(&["remote", "set-head", "origin", "main"])).await;
        g(repo.clone(), s(&["worktree", "add", "--quiet", "-b", "sidefleet/pr123", wt.to_str().unwrap(), "HEAD"])).await;

        // A stand-in gh: no pull request until one is created, open until it's merged.
        let gh_log = tmp.path().join("gh.log");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> {log}\ncase \"$2\" in\n  view) if ! grep -q '^pr create' {log}; then echo 'no pull requests found for branch' >&2; exit 1; fi\n    state=OPEN; grep -q '^pr merge' {log} && state=MERGED\n    echo \"{{\\\"number\\\":5,\\\"url\\\":\\\"https://github.com/o/r/pull/5\\\",\\\"state\\\":\\\"$state\\\",\\\"headRefOid\\\":\\\"$(git -C {wt} rev-parse HEAD)\\\"}}\" ;;\n  create) echo https://github.com/o/r/pull/5 ;;\nesac\n",
            log = gh_log.display(),
            wt = wt.display()
        );
        std::fs::write(bin.join("gh"), script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:{orig_path}", bin.display()));
        let req = |exclude: &[&str]| PrRequest {
            fallback_title: "Fix the thing".into(),
            fallback_body: "Because.".into(),
            draft: true,
            exclude: exclude.iter().map(|x| x.to_string()).collect(),
            messages: vec!["Fix the thing".into(), "Also the docs".into()],
            ..Default::default()
        };

        // Nothing changed yet: no pull request to open.
        assert!(format!("{:#}", open(&wt, "sidefleet/pr123", &req(&[]), None).await.unwrap_err()).contains("nothing to open"));

        // A file left out stays in the worktree, uncommitted.
        std::fs::write(wt.join("f.txt"), "work").unwrap();
        std::fs::write(wt.join("scratch notes.md"), "mine").unwrap();
        // The agent (a stand-in claude that wants to see the diff) writes the title and description.
        let claude = bin.join("claude");
        std::fs::write(&claude, "#!/bin/sh\ngrep -q '+work' || exit 3\necho '{\"is_error\":false,\"structured_output\":{\"title\":\"Do the work\",\"body\":\"It was due.\"}}'\n").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let writer = Writer { agent: sidefleet_core::Agent::Claude, claude_bin: claude.to_str().unwrap(), codex_bin: "/nonexistent/codex" };
        let o = open(&wt, "sidefleet/pr123", &PrRequest { write: true, ..req(&["scratch notes.md"]) }, Some(&writer)).await.unwrap();
        assert_eq!(o.pr, PullRequest { url: "https://github.com/o/r/pull/5".into(), number: 5, state: "open".into(), ..Default::default() });
        assert_eq!(o.branch, "sidefleet/pr123");
        assert!(o.opened && o.written);
        assert_eq!((o.kept_out, o.already_pushed), (vec!["scratch notes.md".to_string()], vec![]));
        assert_eq!(g(wt.clone(), s(&["log", "-1", "--format=%s"])).await, "Do the work");
        assert_eq!(g(wt.clone(), s(&["show", "--name-only", "--format=", "HEAD"])).await, "f.txt");
        assert_eq!(g(wt.clone(), s(&["status", "--porcelain"])).await, "?? \"scratch notes.md\"");
        assert_eq!(g(origin.clone(), s(&["rev-parse", "refs/heads/sidefleet/pr123"])).await, g(wt.clone(), s(&["rev-parse", "HEAD"])).await);
        let log = std::fs::read_to_string(&gh_log).unwrap();
        assert!(log.contains("pr create --head sidefleet/pr123 --title Do the work --body It was due.\n"), "{log}");
        assert!(log.contains("Opened from Sidefleet. --base main --draft"), "{log}");

        // Again: pushed to the open one, named after the latest message; f.txt is already on the branch.
        std::fs::write(wt.join("docs.md"), "docs").unwrap();
        let o = open(&wt, "sidefleet/pr123", &req(&["scratch notes.md", "f.txt"]), None).await.unwrap();
        assert!(!o.opened);
        assert_eq!(o.already_pushed, vec!["f.txt".to_string()]);
        assert_eq!(g(wt.clone(), s(&["log", "-1", "--format=%s"])).await, "Update: Also the docs");

        // Merging: a way that isn't one is refused; then gh merges exactly the pushed commit.
        let m = |method: &str| MergeRequest { method: method.into(), url: "https://github.com/o/r/pull/5".into() };
        assert!(merge(&wt, "sidefleet/pr123", &m("octopus")).await.is_err());
        let merged = merge(&wt, "sidefleet/pr123", &m("squash")).await.unwrap();
        assert_eq!((merged.pr.state.as_str(), merged.left_behind), ("merged", 1));
        let head = g(wt.clone(), s(&["rev-parse", "HEAD"])).await;
        assert!(std::fs::read_to_string(&gh_log).unwrap().contains(&format!("pr merge https://github.com/o/r/pull/5 --squash --match-head-commit {head}")));
        assert!(format!("{:#}", merge(&wt, "sidefleet/pr123", &m("squash")).await.unwrap_err()).contains("merged already"));
        std::env::set_var("PATH", orig_path);
    }

    /// When the agent switched the worktree to a feature branch of its own, opening a PR
    /// pushes and opens from that branch; protected, detached, room, and superseded branches
    /// are still refused.
    #[tokio::test]
    async fn opens_a_pull_request_from_a_switched_feature_branch() {
        let _guard = PATH_LOCK.lock().await;
        let orig_path = std::env::var("PATH").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (origin, repo, wt, bin) = (tmp.path().join("origin.git"), tmp.path().join("repo"), tmp.path().join("wt"), tmp.path().join("bin"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let g = |dir: std::path::PathBuf, args: Vec<String>| async move { git(&dir, &args.iter().map(String::as_str).collect::<Vec<_>>(), None).await.unwrap() };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        g(tmp.path().into(), s(&["init", "--quiet", "--bare", origin.to_str().unwrap()])).await;
        g(repo.clone(), s(&["init", "--quiet", "-b", "main"])).await;
        g(repo.clone(), s(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "init"])).await;
        g(repo.clone(), s(&["remote", "add", "origin", origin.to_str().unwrap()])).await;
        g(repo.clone(), s(&["push", "--quiet", "origin", "main"])).await;
        g(repo.clone(), s(&["remote", "set-head", "origin", "main"])).await;
        g(repo.clone(), s(&["worktree", "add", "--quiet", "-b", "sidefleet/a8f29a86", wt.to_str().unwrap(), "HEAD"])).await;

        // Track PRs per head branch so `view` answers accurately for each branch name.
        let gh_log = tmp.path().join("gh.log");
        let prs_file = tmp.path().join("prs.txt");
        std::fs::write(&prs_file, "").unwrap();
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> {log}\ncase \"$2\" in\n  view)\n    branch=\"$3\"\n    if ! grep -qx \"$branch\" {prs}; then echo \"no pull requests found for branch \\\"$branch\\\"\" >&2; exit 1; fi\n    echo \"{{\\\"number\\\":7,\\\"url\\\":\\\"https://github.com/o/r/pull/7\\\",\\\"state\\\":\\\"OPEN\\\",\\\"headRefOid\\\":\\\"$(git -C {wt} rev-parse HEAD)\\\"}}\" ;;\n  create)\n    while [ $# -gt 0 ]; do\n      if [ \"$1\" = \"--head\" ]; then echo \"$2\" >> {prs}; break; fi\n      shift\n    done\n    echo https://github.com/o/r/pull/7 ;;\nesac\n",
            log = gh_log.display(),
            prs = prs_file.display(),
            wt = wt.display()
        );
        std::fs::write(bin.join("gh"), script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:{orig_path}", bin.display()));

        let req = PrRequest {
            fallback_title: "Add QR sheet".into(),
            fallback_body: "Public sheet.".into(),
            messages: vec!["Add QR sheet".into()],
            ..Default::default()
        };

        // Agent switches the worktree to a feature branch and makes changes.
        g(wt.clone(), s(&["checkout", "--quiet", "-b", "feat/public-qr-sheet"])).await;
        std::fs::write(wt.join("qr.txt"), "sheet").unwrap();

        let o = open(&wt, "sidefleet/a8f29a86", &req, None).await.unwrap();
        assert!(o.opened);
        assert_eq!(o.branch, "feat/public-qr-sheet");
        assert_eq!(o.pr.number, 7);
        assert_eq!(
            g(origin.clone(), s(&["rev-parse", "refs/heads/feat/public-qr-sheet"])).await,
            g(wt.clone(), s(&["rev-parse", "HEAD"])).await
        );
        let log = std::fs::read_to_string(&gh_log).unwrap();
        assert!(log.contains("pr create --head feat/public-qr-sheet --title Add QR sheet"), "{log}");

        // Follow-up push updates the same PR on feat/public-qr-sheet.
        std::fs::write(wt.join("qr2.txt"), "more").unwrap();
        let o2 = open(&wt, "sidefleet/a8f29a86", &req, None).await.unwrap();
        assert!(!o2.opened);
        assert_eq!(o2.branch, "feat/public-qr-sheet");

        // Refuses protected branches, room branches, and detached HEAD.
        g(wt.clone(), s(&["checkout", "--quiet", "-b", "release/1.0"])).await;
        assert!(format!("{:#}", open(&wt, "sidefleet/a8f29a86", &req, None).await.unwrap_err()).contains("protected or default branch"));

        g(wt.clone(), s(&["checkout", "--quiet", "-b", "sidefleet/room-12345678"])).await;
        assert!(format!("{:#}", open(&wt, "sidefleet/a8f29a86", &req, None).await.unwrap_err()).contains("room branch"));

        g(wt.clone(), s(&["checkout", "--quiet", "--detach", "HEAD"])).await;
        assert!(format!("{:#}", open(&wt, "sidefleet/a8f29a86", &req, None).await.unwrap_err()).contains("detached HEAD"));

        // If the original task branch already has an open PR, switching to another branch without a PR is refused.
        std::fs::write(&prs_file, "sidefleet/a8f29a86\n").unwrap();
        g(wt.clone(), s(&["checkout", "--quiet", "-b", "feat/unrelated"])).await;
        std::fs::write(wt.join("untracked.txt"), "stay unstaged").unwrap();
        let err = format!("{:#}", open(&wt, "sidefleet/a8f29a86", &req, None).await.unwrap_err());
        assert!(err.contains("already open on sidefleet/a8f29a86"), "{err}");
        assert_eq!(g(wt.clone(), s(&["diff", "--cached", "--name-only"])).await, "", "index must stay untouched on refusal");

        std::env::set_var("PATH", orig_path);
    }

    /// What `gh pr view` says, boiled down to what the page shows.
    #[test]
    fn reads_checks_review_and_conflicts() {
        let out = r#"{"number":9,"url":"https://github.com/o/r/pull/9","state":"OPEN","title":"Fix it","baseRefName":"main","isDraft":true,
            "reviewDecision":"CHANGES_REQUESTED","mergeable":"CONFLICTING","statusCheckRollup":[
            {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/o/r/actions/runs/1"},
            {"__typename":"CheckRun","name":"lint","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":""},
            {"__typename":"CheckRun","name":"docs","status":"COMPLETED","conclusion":"SKIPPED"},
            {"__typename":"CheckRun","name":"e2e","status":"IN_PROGRESS","conclusion":""},
            {"__typename":"StatusContext","context":"deploy","state":"ERROR","targetUrl":""},
            {"__typename":"StatusContext","context":"preview","state":"PENDING"}]}"#;
        let pr: PullRequest = serde_json::from_str::<GhPr>(out).unwrap().into();
        assert_eq!((pr.state.as_str(), pr.title.as_deref(), pr.base.as_deref(), pr.draft, pr.review.as_deref(), pr.conflicts), ("open", Some("Fix it"), Some("main"), true, Some("changes_requested"), true));
        let c = pr.checks.unwrap();
        assert_eq!((c.passed, c.failed, c.pending), (1, 2, 2));
        assert_eq!(c.failing, vec![
            FailedCheck { name: "test".into(), url: Some("https://github.com/o/r/actions/runs/1".into()) },
            FailedCheck { name: "deploy".into(), url: None },
        ]);

        // No checks, no review asked for, mergeable: nothing extra.
        let pr: PullRequest = serde_json::from_str::<GhPr>(r#"{"number":1,"url":"u","state":"MERGED","reviewDecision":"","mergeable":"UNKNOWN","statusCheckRollup":[]}"#).unwrap().into();
        assert_eq!((pr.review, pr.conflicts, pr.checks), (None, false, None));
    }

    /// `gh pr list`'s answer, as the Pull requests page shows it.
    #[test]
    fn reads_listed_pull_requests() {
        let out = r#"[{"number":12,"url":"https://github.com/o/r/pull/12","title":"Add it","state":"MERGED","isDraft":false,"additions":20,"deletions":3,
            "createdAt":"2026-11-01T10:00:00Z","updatedAt":"2026-11-02T10:00:00Z","headRefName":"sidefleet/ab12","baseRefName":"main",
            "reviewDecision":"APPROVED","statusCheckRollup":[{"__typename":"CheckRun","name":"ci","status":"COMPLETED","conclusion":"SUCCESS"}],"author":{"login":"ada"}}]"#;
        let prs = read_listed("o/r", out).unwrap();
        assert_eq!(prs.len(), 1);
        let p = &prs[0];
        assert_eq!((p.repo.as_str(), p.state.as_str(), p.additions, p.head.as_str(), p.author.as_str(), p.review.as_deref()), ("o/r", "merged", 20, "sidefleet/ab12", "ada", Some("approved")));
        assert_eq!(p.checks.as_ref().map(|c| c.passed), Some(1));
        assert_eq!(p.updated_at.unwrap().to_rfc3339(), "2026-11-02T10:00:00+00:00");
    }
}
