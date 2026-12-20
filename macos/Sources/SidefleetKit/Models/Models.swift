import Foundation

// Shapes returned by the Sidefleet control plane (crates/core/src/models.rs, web/src/lib/sf/types.ts).

public enum RunStatus: Sendable, Hashable, Decodable {
    case queued, running, succeeded, failed, stopped
    /// From a newer control plane.
    case other(String)

    public init(raw: String) {
        switch raw {
        case "queued": self = .queued
        case "running": self = .running
        case "succeeded": self = .succeeded
        case "failed": self = .failed
        case "stopped": self = .stopped
        default: self = .other(raw)
        }
    }

    public init(from decoder: Decoder) throws { self.init(raw: try decoder.singleValueContainer().decode(String.self)) }

    public var isTerminal: Bool { self != .queued && self != .running }
    public var isLive: Bool { !isTerminal }
    public var label: String {
        switch self {
        case .queued: "Queued"
        case .running: "Running"
        case .succeeded: "Done"
        case .failed: "Failed"
        case .stopped: "Stopped"
        case .other(let s): s
        }
    }
}

public enum AgentID: String, Sendable, Hashable, Decodable, CaseIterable, Identifiable {
    case claude, codex, opencode, antigravity
    public var id: String { rawValue }

    /// Anything unknown reads as Claude Code, as the page does.
    public init(from decoder: Decoder) throws {
        self = AgentID(rawValue: (try? decoder.singleValueContainer().decode(String.self)) ?? "") ?? .claude
    }
}

public struct ImageRef: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var mediaType: String
    public var bytes: Int

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        mediaType = f.str("media_type")
        bytes = f.int("bytes")
    }
}

public struct PullRequest: Sendable, Hashable, Decodable {
    public var url: String
    public var number: Int
    /// `open`, `merged` or `closed`.
    public var state: String
    // What its machine saw when it last looked; older machines report none of these.
    public var title: String?
    /// The branch it merges into.
    public var base: String?
    public var draft: Bool
    /// `approved`, `changes_requested` or `review_required`; nil when the repo asks for no review.
    public var review: String?
    /// GitHub can't merge it cleanly into `base`.
    public var conflicts: Bool
    /// The checks on its last commit; nil when it has none.
    public var checks: PRChecks?

    public init(url: String, number: Int, state: String, title: String? = nil, base: String? = nil, draft: Bool = false,
                review: String? = nil, conflicts: Bool = false, checks: PRChecks? = nil) {
        self.url = url
        self.number = number
        self.state = state
        self.title = title
        self.base = base
        self.draft = draft
        self.review = review
        self.conflicts = conflicts
        self.checks = checks
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        url = f.str("url")
        number = f.int("number")
        state = f.opt("state") ?? "open"
        title = f.opt("title")
        base = f.opt("base")
        draft = f.bool("draft")
        review = f.opt("review")
        conflicts = f.bool("conflicts")
        checks = f.opt("checks")
    }

    public var isOpen: Bool { state == "open" }

    /// The state as a word: Open, Draft, Merged or Closed.
    public var stateLabel: String {
        switch state {
        case "merged": "Merged"
        case "closed": "Closed"
        default: draft ? "Draft" : "Open"
        }
    }
}

/// A pull request's checks, counted, with the first few that failed by name.
public struct PRChecks: Sendable, Hashable, Decodable {
    public struct Failed: Sendable, Hashable, Decodable {
        public var name: String
        public var url: String?
        public init(name: String, url: String? = nil) {
            self.name = name
            self.url = url
        }
    }

    public var passed: Int
    public var failed: Int
    public var pending: Int
    public var failing: [Failed]

    public init(passed: Int, failed: Int, pending: Int, failing: [Failed] = []) {
        self.passed = passed
        self.failed = failed
        self.pending = pending
        self.failing = failing
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        passed = f.int("passed")
        failed = f.int("failed")
        pending = f.int("pending")
        failing = f.opt("failing") ?? []
    }

    public var total: Int { passed + failed + pending }

    /// One line on how they went, as the thread says it.
    public var summary: String {
        let s = total == 1 ? "" : "s"
        if failed > 0 {
            let names = failing.map(\.name).joined(separator: ", ")
            return "\(failed) of \(total) check\(s) failed" + (names.isEmpty ? "" : ": \(names)") + (pending > 0 ? " · \(pending) still running" : "")
        }
        if pending > 0 { return "\(pending) of \(total) check\(s) still running" }
        return total == 1 ? "The check passed" : "All \(total) checks passed"
    }
}

public enum RunKind: String, Sendable, Hashable {
    case agent, restore, pr, merge, integrate
}

/// How a pull request is merged: `POST /v1/runs/:root/pr/merge {method}`.
public enum MergeMethod: String, Sendable, Hashable, CaseIterable {
    case squash, merge, rebase

    /// As the menu says it.
    public var title: String {
        switch self {
        case .squash: "Squash and merge"
        case .merge: "Create a merge commit"
        case .rebase: "Rebase and merge"
        }
    }

    /// As the confirmation says it: "Confirm squash and merge".
    public var verb: String {
        switch self {
        case .squash: "squash and merge"
        case .merge: "merge"
        case .rebase: "rebase and merge"
        }
    }
}

/// What `POST /v1/runs/:root/pr` can ask for; everything optional.
public struct PROptions: Sendable, Hashable {
    public var title: String?
    public var body: String?
    public var draft = false
    /// Changed files to leave out of the commit; they stay in the worktree.
    public var exclude: [String] = []

    public init(title: String? = nil, body: String? = nil, draft: Bool = false, exclude: [String] = []) {
        self.title = title
        self.body = body
        self.draft = draft
        self.exclude = exclude
    }

    var json: JSONValue? {
        var o: [String: JSONValue] = [:]
        if let t = title?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty { o["title"] = .string(t) }
        if let b = body?.trimmingCharacters(in: .whitespacesAndNewlines), !b.isEmpty { o["body"] = .string(b) }
        if draft { o["draft"] = .bool(true) }
        if !exclude.isEmpty { o["exclude"] = .array(exclude.map { .string($0) }) }
        return o.isEmpty ? nil : .object(o)
    }
}

public struct Run: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var task: String
    /// On a thread's first run: its topic, once the agent has written one.
    public var title: String?
    public var agent: AgentID
    public var model: String
    public var effort: String?
    public var repo: String
    public var status: RunStatus
    public var workerID: String?
    public var stopRequested: Bool
    public var createdAt: Date
    public var startedAt: Date?
    public var finishedAt: Date?
    public var result: JSONValue?
    public var parentID: String?
    public var sessionID: String?
    public var pinnedWorkerID: String?
    public var permissionMode: String?
    public var isolation: String
    public var failover: Bool
    public var movedFrom: String?
    public var resumeFromBranch: String?
    public var images: [ImageRef]
    public var kind: RunKind
    public var forkedFrom: String?
    public var archivedAt: Date?
    public var snoozedUntil: Date?
    /// On a thread's first run: when it was pinned to the top of the list.
    public var pinnedAt: Date?
    public var pr: PullRequest?
    public var createdBy: String?
    public var roomID: String?
    public var context: String?
    public var startAt: Date?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        task = f.str("task")
        title = f.opt("title")
        agent = f.opt("agent") ?? .claude
        model = f.str("model")
        effort = f.opt("effort")
        repo = f.str("repo")
        status = f.opt("status") ?? .other("unknown")
        workerID = f.opt("worker_id")
        stopRequested = f.bool("stop_requested")
        createdAt = f.date("created_at") ?? Date(timeIntervalSince1970: 0)
        startedAt = f.date("started_at")
        finishedAt = f.date("finished_at")
        result = f.opt("result")
        parentID = f.opt("parent_id")
        sessionID = f.opt("session_id")
        pinnedWorkerID = f.opt("pinned_worker_id")
        permissionMode = f.opt("permission_mode")
        isolation = f.opt("isolation") ?? "worktree"
        failover = f.bool("failover")
        movedFrom = f.opt("moved_from")
        resumeFromBranch = f.opt("resume_from_branch")
        images = f.opt("images") ?? []
        kind = f.opt("kind", String.self).flatMap(RunKind.init(rawValue:)) ?? .agent
        forkedFrom = f.opt("forked_from")
        archivedAt = f.date("archived_at")
        snoozedUntil = f.date("snoozed_until")
        pinnedAt = f.date("pinned_at")
        pr = f.opt("pr")
        createdBy = f.opt("created_by")
        roomID = f.opt("room_id")
        context = f.opt("context")
        startAt = f.date("start_at")
    }

    /// What to call the thread this run starts: its topic, else the first line of its message.
    public var topic: String {
        if let title, !title.isEmpty { return title }
        return task.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.first { !$0.isEmpty } ?? ""
    }

    /// Whether the message is long enough to fold at the top of its thread, so the conversation
    /// under it stays in view.
    public var foldable: Bool {
        task.count > 700 || task.trimmingCharacters(in: .whitespacesAndNewlines).split(omittingEmptySubsequences: false, whereSeparator: \.isNewline).count > 10
    }

    /// A queued run still waiting for its start time.
    public func isScheduled(now: Date) -> Bool {
        guard status == .queued, let startAt else { return false }
        return startAt > now
    }
}

/// A thread's title being written again by its agent, on the machine it ran on
/// (`/v1/runs/:id/title/regenerate`).
public struct TitleJob: Sendable, Hashable, Decodable {
    public enum State: String, Sendable, Hashable { case waiting, working, done, failed }
    public var id: String
    public var state: State
    /// The new title, once it's done.
    public var title: String?
    /// Why there is none, when it failed.
    public var message: String?

    public var finished: Bool { state == .done || state == .failed }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        state = f.opt("state", String.self).flatMap(State.init(rawValue:)) ?? .waiting
        title = f.opt("title")
        message = f.opt("message")
    }
}

/// A thread in the list: its first run plus what the whole thread is doing.
@dynamicMemberLookup
public struct RunSummary: Sendable, Hashable, Decodable, Identifiable {
    public var run: Run
    public var followUps: Int
    public var threadStatus: RunStatus
    public var lastActivityAt: Date
    public var pendingApprovals: Int
    public var latestAgent: AgentID
    public var latestModel: String
    public var latestEffort: String?
    public var latestWorkerID: String?
    /// Why a queued thread can't start: every machine that could run it has the agent suspended.
    public var blocked: SuspendedBlock?
    /// Why a queued thread can't start now: every machine that could run it has its slots taken.
    public var busy: BusyBlock?

    public var id: String { run.id }

    public subscript<T>(dynamicMember path: WritableKeyPath<Run, T>) -> T {
        get { run[keyPath: path] }
        set { run[keyPath: path] = newValue }
    }

    public init(from decoder: Decoder) throws {
        run = try Run(from: decoder)
        let f = try Fields(decoder)
        followUps = f.int("follow_ups")
        threadStatus = f.opt("thread_status") ?? run.status
        lastActivityAt = f.date("last_activity_at") ?? run.createdAt
        pendingApprovals = f.int("pending_approvals")
        latestAgent = f.opt("latest_agent") ?? run.agent
        latestModel = f.opt("latest_model") ?? run.model
        latestEffort = f.opt("latest_effort") ?? run.effort
        latestWorkerID = f.opt("latest_worker_id") ?? run.workerID
        let block = f.opt("blocked", JSONValue.self)
        blocked = block?["reason"]?.string == "agent_suspended" ? f.opt("blocked") : nil
        busy = block?["reason"]?.string == "busy" ? f.opt("blocked") : nil
    }

    public var isLive: Bool { threadStatus.isLive }
    public func isSnoozed(now: Date) -> Bool { (run.snoozedUntil ?? .distantPast) > now }
}

/// Every slot on the machine that would run a queued task is taken: by which tasks. The web
/// app's busy.ts says the same.
public struct BusyBlock: Sendable, Hashable, Decodable {
    public struct Holder: Sendable, Hashable, Decodable, Identifiable {
        public var taskID: String
        public var title: String
        public var waitingOnYou: Bool
        public var id: String { taskID }

        public init(taskID: String, title: String, waitingOnYou: Bool) {
            self.taskID = taskID
            self.title = title
            self.waitingOnYou = waitingOnYou
        }

        public init(from decoder: Decoder) throws {
            let f = try Fields(decoder)
            taskID = f.str("task_id")
            title = f.str("title")
            waitingOnYou = f.bool("waiting_on_you")
        }
    }

    public var machine: String
    public var workerID: String
    public var busy: Int
    public var slots: Int
    /// How many machines could run it (all full); `machine` is the first.
    public var machines: Int
    public var holders: [Holder]

    public init(machine: String, workerID: String, busy: Int, slots: Int, machines: Int = 1, holders: [Holder]) {
        self.machine = machine
        self.workerID = workerID
        self.busy = busy
        self.slots = slots
        self.machines = machines
        self.holders = holders
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        machine = f.str("machine")
        workerID = f.str("worker_id")
        busy = f.int("busy")
        slots = f.int("slots")
        machines = max(1, f.int("machines"))
        holders = f.opt("holders") ?? []
    }

    /// The sidebar row.
    public var short: String { "Waiting for a free slot on \(machine)" }

    /// "a task waiting for your approval", "2 running tasks", "1 running task and 1 waiting for your approval".
    public var holdersText: String {
        let waiting = holders.filter(\.waitingOnYou).count
        let running = holders.count - waiting
        var parts: [String] = []
        if running > 0 { parts.append(running == 1 ? "1 running task" : "\(running) running tasks") }
        if waiting > 0 { parts.append(waiting == 1 && running == 0 ? "a task waiting for your approval" : "\(waiting) waiting for your approval") }
        return parts.joined(separator: " and ")
    }

    /// "Waiting for a free slot on <machine>: 1 of 1 busy (a task waiting for your approval)."
    public var note: String {
        let others = machines - 1
        let place = others > 0 ? "\(machine) and the other \(others == 1 ? "machine" : "\(others) machines") that could run it" : machine
        let held = holdersText
        return "Waiting for a free slot on \(place): \(busy) of \(slots) busy\(held.isEmpty ? "" : " (\(held))")."
    }
}

/// A queued task's agent is suspended on the machine that would run it: who did it and why.
public struct SuspendedBlock: Sendable, Hashable, Decodable {
    /// The suspended agent's record on the control plane.
    public var agentID: String?
    public var agent: AgentID
    /// The agent's own name on the control plane, when it has one.
    public var agentName: String?
    public var machine: String
    public var workerID: String
    public var by: String?
    public var why: String?
    public var at: Date?

    public init(agentID: String?, agent: AgentID, agentName: String? = nil, machine: String, workerID: String, by: String? = nil, why: String? = nil, at: Date? = nil) {
        self.agentID = agentID
        self.agent = agent
        self.agentName = agentName
        self.machine = machine
        self.workerID = workerID
        self.by = by
        self.why = why
        self.at = at
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        agentID = f.opt("agent_id")
        agent = f.opt("agent") ?? .claude
        agentName = f.opt("agent_name")
        machine = f.str("machine")
        workerID = f.str("worker_id")
        by = f.opt("by")
        why = f.opt("why")
        at = f.date("at")
    }

    /// The sidebar row: "Claude Code suspended on <machine>".
    public var short: String { "\(Format.agentName(agent)) suspended on \(machine)" }
    /// The thread's notice.
    public var note: String { "\(Format.agentName(agent)) is suspended on \(machine), so this task waits until it's reactivated." }
    /// "Suspended by Dana: Unexpected writes to the ledger table".
    public var detail: String? {
        guard by != nil || why != nil else { return nil }
        return "Suspended\(by.map { " by \($0)" } ?? "")\(why.map { ": \($0)" } ?? ".")"
    }
}

public struct RunEvent: Sendable, Hashable, Decodable {
    public var runID: String
    /// `assistant_live` frames aren't stored and have no sequence number.
    public var seq: Int?
    public var kind: String
    public var payload: JSONValue
    public var at: Date

    public init(runID: String, seq: Int?, kind: String, payload: JSONValue, at: Date) {
        self.runID = runID
        self.seq = seq
        self.kind = kind
        self.payload = payload
        self.at = at
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        runID = f.str("run_id")
        seq = f.opt("seq", Double.self).map { Int($0) }
        kind = f.str("kind")
        payload = f.opt("payload") ?? .object([:])
        at = f.date("at") ?? Date()
    }
}

public struct SystemStats: Sendable, Hashable, Decodable {
    public var cpuCores: Int
    public var cpuPercent: Double
    public var memTotalMB: Double
    public var memUsedMB: Double
    public var diskTotalGB: Double
    public var diskFreeGB: Double
    public var uptimeSecs: Int

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        cpuCores = f.int("cpu_cores")
        cpuPercent = f.opt("cpu_percent") ?? 0
        memTotalMB = f.opt("mem_total_mb") ?? 0
        memUsedMB = f.opt("mem_used_mb") ?? 0
        diskTotalGB = f.opt("disk_total_gb") ?? 0
        diskFreeGB = f.opt("disk_free_gb") ?? 0
        uptimeSecs = f.int("uptime_secs")
    }
}

public struct AgentCapability: Sendable, Hashable, Decodable {
    public var version: String
    public var signedIn: Bool?
    public var signInError: String?
    /// Codex, opencode and Antigravity: the models the machine offers.
    public var models: [String]
    /// Claude Code: what each alias runs here, `fable` to `claude-fable-5-2`. Empty from older
    /// workers, and when Claude Code wouldn't say.
    public var aliases: [String: String]
    public var modelsTotal: Int?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        version = f.str("version")
        signedIn = f.opt("signed_in")
        signInError = f.opt("sign_in_error")
        // One key, two shapes: a list for Codex, opencode and Antigravity, a map for Claude Code.
        models = f.opt("models") ?? []
        aliases = f.opt("models") ?? [:]
        modelsTotal = f.opt("models_total", Double.self).map { Int($0) }
    }
}

public struct AgentCapabilities: Sendable, Hashable, Decodable {
    public var claude: AgentCapability?
    public var codex: AgentCapability?
    public var opencode: AgentCapability?
    /// Google's Antigravity CLI (`agy`); its model ids carry the effort (`gemini-4-neon-high`).
    public var antigravity: AgentCapability?
    public var ollama: AgentCapability?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        claude = f.opt("claude")
        codex = f.opt("codex")
        opencode = f.opt("opencode")
        antigravity = f.opt("antigravity")
        ollama = f.opt("ollama")
    }

    public subscript(agent: AgentID) -> AgentCapability? {
        switch agent {
        case .claude: claude
        case .codex: codex
        case .opencode: opencode
        case .antigravity: antigravity
        }
    }
}

public struct RepoRef: Sendable, Hashable, Decodable {
    public var name: String
    public var path: String
    public var id: String?
    /// When the checkout last had a commit; nil from older workers.
    public var lastCommitAt: Date?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        name = f.str("name")
        path = f.str("path")
        id = f.opt("id")
        lastCommitAt = f.date("last_commit_at")
    }

    /// A repo's identity across machines; older workers only report the folder name.
    public var key: String { (id?.isEmpty ?? true) ? name : id! }
}

public struct Slots: Sendable, Hashable, Decodable {
    public var parallel: Int
    public var active: Int

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        parallel = f.int("parallel")
        active = f.int("active")
    }
}

public struct Capabilities: Sendable, Hashable, Decodable {
    public var agents: AgentCapabilities?
    public var repos: [RepoRef]
    public var hostname: String
    public var os: String
    public var version: String
    public var system: SystemStats?
    public var slots: Slots?
    /// This worker's build answers Clean up.
    public var canCleanWorktrees: Bool
    /// This worker's build leaves files out of a pull request, has the agent write it, merges it,
    /// and lists pull requests for the Pull requests screen.
    public var canManagePRs: Bool
    /// Where this worker makes new projects (its repos folder); nil on builds that can't.
    public var newReposRoot: String?
    /// Agents installed here whose sign-in expired: the machine takes no tasks for them.
    public var signedOut: [SignedOutAgent]
    /// This worker's build signs agents in when the page asks.
    public var canSignIn: Bool
    /// This worker's build can give Claude Code a one-year sign-in, and remove it.
    public var canKeepSignedIn: Bool
    /// The one-year Claude Code token this machine runs with, if it has one.
    public var claudeToken: ClaudeToken?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        agents = f.opt("agents")
        repos = f.opt("repos") ?? []
        hostname = f.str("hostname")
        os = f.str("os")
        version = f.str("version")
        system = f.opt("system")
        slots = f.opt("slots")
        canCleanWorktrees = f.bool("can_clean_worktrees")
        canManagePRs = f.bool("can_manage_prs")
        newReposRoot = f.opt("new_repos_root")
        signedOut = f.opt("signed_out") ?? []
        canSignIn = f.bool("can_sign_in")
        canKeepSignedIn = f.bool("can_keep_signed_in")
        claudeToken = f.opt("claude_token")
    }
}

/// A one-year Claude Code token (`claude setup-token`) a machine runs Claude Code with. The
/// token itself never leaves the machine: this says when it was saved, by whom, and whether
/// Sidefleet put it there (and so may take it off).
public struct ClaudeToken: Sendable, Hashable, Decodable {
    public var savedAt: Date?
    /// Who saved it, by login.
    public var by: String?
    /// Sidefleet saved it, so it can remove it; false for one set some other way.
    public var removable: Bool

    public init(savedAt: Date? = nil, by: String? = nil, removable: Bool = true) {
        self.savedAt = savedAt
        self.by = by
        self.removable = removable
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        savedAt = f.date("saved_at")
        by = f.opt("by")
        removable = f.bool("removable")
    }
}

/// An agent on a machine whose sign-in expired.
public struct SignedOutAgent: Sendable, Hashable, Decodable {
    public var agent: AgentID
    public var since: Date?
    /// The agent's own words, one line.
    public var message: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        agent = f.opt("agent") ?? .claude
        since = f.date("since")
        message = f.str("message")
    }
}

public struct Owner: Sendable, Hashable, Decodable {
    public var id: String
    public var login: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        login = f.str("login")
    }
}

public struct Worker: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var displayName: String
    public var capabilities: Capabilities
    public var lastHeartbeatAt: Date?
    public var online: Bool
    public var updateRequested: Bool
    public var outdated: Bool
    public var limitedUntil: [String: Date]
    public var owner: Owner?
    /// Absent on older control planes, which means yours.
    public var mine: Bool
    public var guest: Bool
    /// What it's been asked to do with its worktrees and hasn't reported back on: `preview` or `remove`.
    public var worktreeCleanupPending: String?
    /// What the last cleanup did.
    public var worktreeCleanup: WorktreeCleanupTotals?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        displayName = f.opt("display_name") ?? id
        worktreeCleanupPending = f.opt("worktree_cleanup_pending")
        worktreeCleanup = f.opt("worktree_cleanup")
        capabilities = try f.req("capabilities")
        lastHeartbeatAt = f.date("last_heartbeat_at")
        online = f.bool("online")
        updateRequested = f.bool("update_requested")
        outdated = f.bool("outdated")
        limitedUntil = (f.opt("limited_until", [String: String?].self) ?? [:]).reduce(into: [:]) { out, kv in
            if let s = kv.value, let d = Timestamp.parse(s) { out[kv.key] = d }
        }
        owner = f.opt("owner")
        mine = f.opt("mine") ?? true
        guest = f.bool("guest")
    }

    public func hasAgent(_ agent: AgentID) -> Bool { capabilities.agents?[agent] != nil }
    /// Installed here, but its sign-in expired: it takes no tasks for this agent.
    public func isSignedOut(_ agent: AgentID) -> Bool { capabilities.signedOut.contains { $0.agent == agent } }
    /// Installed and signed in: it can take tasks for this agent.
    public func canRun(_ agent: AgentID) -> Bool { hasAgent(agent) && !isSignedOut(agent) }
    public func hasRepo(_ key: String) -> Bool { capabilities.repos.contains { $0.key == key } }
}

public struct MyMachine: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var displayName: String
    /// The org it connected to; it serves you in all of yours.
    public var orgID: String
    public var orgName: String
    public var online: Bool
    public var lastHeartbeatAt: Date?
    public var repos: [String]
    public var agents: [AgentID]

    /// Machine ids are only unique within an org.
    public var key: String { orgID + id }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        displayName = f.opt("display_name") ?? id
        orgID = f.opt("org", JSONValue.self)?["id"]?.string ?? ""
        orgName = f.opt("org", JSONValue.self)?["name"]?.string ?? ""
        online = f.bool("online")
        lastHeartbeatAt = f.date("last_heartbeat_at")
        repos = f.opt("repos") ?? []
        agents = f.opt("agents") ?? []
    }
}

public struct Member: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var login: String
    public var role: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        login = f.str("login")
        role = f.opt("role") ?? "member"
    }
}

public struct Setup: Sendable, Hashable, Decodable {
    public var controlURL: String
    public var workerToken: String
    public var version: String
    public var build: String?
    public var hostWorker: String?
    public var hosted: Bool

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        controlURL = f.str("control_url")
        workerToken = f.str("worker_token")
        version = f.str("version")
        build = f.opt("build")
        hostWorker = f.opt("host_worker")
        hosted = f.bool("hosted")
    }
}

public struct AuthMethods: Sendable, Hashable, Decodable {
    public var github: Bool
    public var devKey: Bool
    public var hosted: Bool

    public init(github: Bool, devKey: Bool, hosted: Bool) {
        self.github = github
        self.devKey = devKey
        self.hosted = hosted
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        github = f.bool("github")
        devKey = f.opt("dev_key") ?? true
        hosted = f.bool("hosted")
    }
}

public struct OrgLimits: Sendable, Hashable, Decodable {
    public var machines: Int
    public var parallelRuns: Int

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        machines = f.int("machines")
        parallelRuns = f.int("parallel_runs")
    }
}

public struct Org: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var name: String
    public var slug: String
    public var plan: String
    public var role: String
    public var limits: OrgLimits?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        name = f.str("name")
        slug = f.str("slug")
        plan = f.opt("plan") ?? "free"
        role = f.opt("role") ?? "member"
        limits = f.opt("limits")
    }
}

public struct User: Sendable, Hashable, Decodable {
    public var id: String
    public var login: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        login = f.str("login")
    }
}

public struct Me: Sendable, Hashable, Decodable {
    /// Nil with the developer key.
    public var user: User?
    public var orgs: [Org]

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        user = f.opt("user")
        orgs = f.opt("orgs") ?? []
    }
}

public struct WorkerToken: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var name: String
    public var prefix: String
    public var createdAt: Date?
    public var revokedAt: Date?
    public var lastUsedAt: Date?
    public var token: String?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        name = f.str("name")
        prefix = f.str("prefix")
        createdAt = f.date("created_at")
        revokedAt = f.date("revoked_at")
        lastUsedAt = f.date("last_used_at")
        token = f.opt("token")
    }
}

public struct Enrollment: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var code: String
    public var machineName: String
    public var hostname: String
    public var os: String
    public var repoCount: Int
    public var status: String
    public var expiresAt: Date?
    public var createdAt: Date?
    public var workerID: String
    /// The Sidefleet build asking to join.
    public var version: String
    /// Claude Code on that machine, and whether it's signed in.
    public var claude: AgentCapability?

    private struct Agents: Decodable {
        var agents: AgentCapabilities?

        init(from decoder: Decoder) throws {
            agents = (try Fields(decoder)).opt("agents")
        }
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        code = f.str("code")
        machineName = f.str("machine_name")
        createdAt = f.date("created_at")
        workerID = f.str("worker_id")
        claude = f.opt("capabilities", Agents.self)?.agents?.claude
        let caps: JSONValue? = f.opt("capabilities")
        version = caps?["version"]?.string ?? ""
        hostname = caps?["hostname"]?.string ?? ""
        os = caps?["os"]?.string ?? ""
        repoCount = caps?["repo_count"]?.int ?? 0
        status = f.opt("status") ?? "pending"
        expiresAt = f.date("expires_at")
    }
}

/// Why a task waits on you (crates/server/src/attention.rs).
public struct InboxItem: Sendable, Hashable, Decodable, Identifiable {
    /// Waits for a command to be approved: in the inbox until it's answered, seen or not.
    public var isHeld: Bool { reason == "approval_needed" }
    public var id: String
    public var runID: String
    public var title: String
    public var repo: String
    public var agent: AgentID
    /// Unknown reasons may appear from newer control planes; show their label.
    public var reason: String
    public var label: String
    public var detail: String?
    public var since: Date
    /// Waiting on an agent whose sign-in expired: where, for a Sign in button.
    public var signIn: SignInTarget?
    /// `machine` for an item about a machine rather than a task (a signed-out agent no task
    /// has run into yet): it opens Machines.
    public var kind: String?
    public var isMachine: Bool { kind == "machine" }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        signIn = f.opt("sign_in")
        kind = f.opt("kind")
        id = try f.req("id")
        runID = f.opt("run_id") ?? id
        title = f.str("title")
        repo = f.str("repo")
        agent = f.opt("agent") ?? .claude
        reason = f.str("reason")
        label = f.str("label")
        detail = f.opt("detail")
        since = f.date("since") ?? Date()
    }
}

struct InboxPayload: Decodable {
    var items: [InboxItem]

    init(from decoder: Decoder) throws {
        items = (try Fields(decoder)).opt("items") ?? []
    }
}

struct CreatedRun: Decodable {
    var id: String

    init(from decoder: Decoder) throws {
        id = try (try Fields(decoder)).req("id")
    }
}

struct AddedRepos: Decodable {
    var added: [String]

    init(from decoder: Decoder) throws {
        added = (try Fields(decoder)).opt("added") ?? []
    }
}

public struct ApprovalDecision: Sendable, Hashable, Decodable {
    public var status: String
    public var decidedBy: String?
    public var message: String?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        status = f.str("status")
        decidedBy = f.opt("decided_by")
        message = f.opt("message")
    }
}
