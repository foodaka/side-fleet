import Foundation

// The control plane's pages: agents, activity, approvals, policies, the audit log and the
// dashboard (docs/API.md, "Control plane"). A port of web/src/lib/sf/control.ts.

/// How a status, decision or outcome is coloured.
public enum ControlTone: Sendable, Hashable {
    case ok, warn, err, run, off
}

/// A label and its colour.
public struct Labelled: Sendable, Hashable {
    public var label: String
    public var tone: ControlTone

    public init(_ label: String, _ tone: ControlTone) {
        self.label = label
        self.tone = tone
    }
}

public struct UserRef: Sendable, Hashable, Decodable {
    public var id: String
    public var login: String

    public init(id: String, login: String) {
        self.id = id
        self.login = login
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        login = f.str("login")
    }
}

/// A policy as other records point at it.
public struct ScopedPolicyRef: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var name: String
    public var priority: Int?
    public var scope: String
    public var appliesTo: String
    public var decision: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        name = f.str("name")
        priority = f.opt("priority", Double.self).map { Int($0) }
        scope = f.str("scope")
        appliesTo = f.str("applies_to")
        decision = f.str("decision")
    }

    /// `Organisation · priority 10`, `Team Platform · priority 20`.
    public var scopeLabel: String {
        let name = ControlLabels.scope(scope)
        let target = (scope == "team" || scope == "repo") && !appliesTo.isEmpty ? " \(scope == "repo" ? Format.repoLabel(appliesTo) : appliesTo)" : ""
        return priority.map { "\(name)\(target) · priority \($0)" } ?? "\(name)\(target)"
    }
}

// MARK: Agents

public struct Suspension: Sendable, Hashable, Decodable {
    public var at: Date?
    public var by: String
    public var reason: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        at = f.date("at")
        by = f.str("by")
        reason = f.str("reason")
    }
}

/// The Edit sheet's fields for an agent. `owner` is a member's id or a name typed in for someone
/// without an account here (a single-user install has no members).
public struct AgentEdit: Sendable, Hashable {
    public var description: String
    public var team: String
    public var environment: String
    public var risk: String
    public var owner: String

    public init(_ a: ControlAgent) {
        description = a.description
        team = a.team
        environment = a.environment
        risk = a.risk
        owner = a.owner.map { $0.id.isEmpty ? $0.login : $0.id } ?? ""
    }

    /// The body that sets an owner: `owner_id` for a member, else `owner_name`.
    public static func ownerChange(_ value: String, members: [Member]) -> [String: JSONValue] {
        members.contains { $0.id == value } ? ["owner_id": .string(value)] : ["owner_name": .string(value.trimmingCharacters(in: .whitespaces))]
    }

    /// What changed against `a`; the owner only for org owners (the server refuses it otherwise).
    public func changes(from a: ControlAgent, members: [Member], isOrgOwner: Bool) -> [String: JSONValue] {
        var out: [String: JSONValue] = [:]
        let trim = { (s: String) in s.trimmingCharacters(in: .whitespacesAndNewlines) }
        if trim(description) != a.description { out["description"] = .string(trim(description)) }
        if trim(team) != a.team { out["team"] = .string(trim(team)) }
        if trim(environment) != a.environment { out["environment"] = .string(trim(environment)) }
        if risk != a.risk { out["risk"] = .string(risk) }
        if isOrgOwner, !trim(owner).isEmpty, owner != AgentEdit(a).owner {
            out.merge(Self.ownerChange(owner, members: members)) { $1 }
        }
        return out
    }
}

public struct ControlAgent: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var name: String
    public var description: String
    public var kind: String
    public var provider: String
    public var model: String
    public var runtime: String
    public var host: String
    public var workerID: String?
    public var environment: String
    public var team: String
    public var owner: UserRef?
    public var risk: String
    public var source: String
    public var status: String
    public var pendingApprovals: Int
    public var credentials: [String]
    public var canCancel: Bool
    public var suspension: Suspension?
    public var createdAt: Date?
    public var lastActiveAt: Date?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        name = f.str("name")
        description = f.str("description")
        kind = f.str("kind")
        provider = f.str("provider")
        model = f.str("model")
        runtime = f.str("runtime")
        host = f.str("host")
        workerID = f.opt("worker_id")
        environment = f.str("environment")
        team = f.str("team")
        owner = f.opt("owner")
        risk = f.opt("risk") ?? "unknown"
        source = f.str("source")
        status = f.opt("status") ?? "idle"
        pendingApprovals = f.int("pending_approvals")
        credentials = f.opt("credentials") ?? []
        canCancel = f.bool("can_cancel")
        suspension = f.opt("suspension")
        createdAt = f.date("created_at")
        lastActiveAt = f.date("last_active_at")
    }

    public var isSuspended: Bool { status == "suspended" }
    public var ownerLabel: String { owner?.login ?? "Unassigned" }
    public var statusLabel: Labelled { ControlLabels.status(status) }
    public var riskLabel: Labelled { ControlLabels.risk(risk) }
    public var kindName: String { ControlLabels.kind(kind) }

    /// What the suspend sheet says about stopping the running task.
    public var cancelNote: String {
        if canCancel {
            return "Supported here. The Sidefleet worker on \(host.isEmpty ? "its machine" : host) stops the task, as the Stop button does."
        }
        let where_ = host.isEmpty ? "" : " on \(host)"
        return "Not possible: this agent runs outside a Sidefleet worker. Its next call through the gateway is denied, but the process keeps running until someone stops it\(where_)."
    }

    /// Matches the agents list's filter: name, owner, team or id.
    public func matches(_ query: String) -> Bool {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return true }
        return [name, owner?.login ?? "", team, id].joined(separator: " ").lowercased().contains(q)
    }
}

public struct AgentPermission: Sendable, Hashable, Decodable, Identifiable {
    public var action: String
    public var tool: String
    public var decision: String
    public var policy: PolicyRef?
    public var source: String

    public var id: String { action }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        action = f.str("action")
        tool = f.str("tool")
        decision = f.str("decision")
        policy = f.opt("policy")
        source = f.opt("source") ?? (f.opt("policy", PolicyRef.self)?.name ?? "Default deny")
    }

    public var decided: Labelled { ControlLabels.decision(decision) }
}

public struct Incident: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var suspendedAt: Date?
    public var suspendedBy: String
    public var reason: String
    public var revoked: [String]
    public var cancelledRuns: Int
    public var cancelledApprovals: Int
    public var notStopped: String?
    public var reactivatedAt: Date?
    public var reactivatedBy: String?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        suspendedAt = f.date("suspended_at")
        suspendedBy = f.str("suspended_by")
        reason = f.str("reason")
        revoked = f.opt("revoked") ?? []
        cancelledRuns = f.int("cancelled_runs")
        cancelledApprovals = f.int("cancelled_approvals")
        notStopped = f.opt("not_stopped")
        reactivatedAt = f.date("reactivated_at")
        reactivatedBy = f.opt("reactivated_by")
    }

    public var isOpen: Bool { reactivatedAt == nil }
}

/// `GET /v1/agents/:id`.
public struct AgentDetail: Sendable, Hashable, Decodable {
    public var agent: ControlAgent
    public var permissions: [AgentPermission]
    public var policies: [ScopedPolicyRef]
    public var incidents: [Incident]

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        agent = try f.req("agent")
        permissions = f.opt("permissions") ?? []
        policies = f.opt("policies") ?? []
        incidents = f.opt("incidents") ?? []
    }
}

/// `POST /v1/agents`: the agent and its key, shown once.
public struct RegisteredAgent: Sendable, Hashable, Decodable {
    public var agent: ControlAgent
    public var key: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        agent = try f.req("agent")
        key = f.str("key")
    }
}

/// `POST /v1/agents/:id/suspend`.
public struct SuspendResult: Sendable, Hashable, Decodable {
    public var agent: ControlAgent
    public var incident: Incident

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        agent = try f.req("agent")
        incident = try f.req("incident")
    }
}

/// What a new agent is registered with.
public struct NewAgent: Sendable, Hashable {
    public var name = ""
    public var description = ""
    public var team = ""
    public var runtime = ""
    public var host = ""
    public var model = ""
    public var risk = "unknown"

    public init() {}

    var json: JSONValue {
        var o: [String: JSONValue] = ["name": .string(name.trimmingCharacters(in: .whitespaces)), "risk": .string(risk)]
        for (k, v) in [("description", description), ("team", team), ("runtime", runtime), ("host", host), ("model", model)] {
            let t = v.trimmingCharacters(in: .whitespaces)
            if !t.isEmpty { o[k] = .string(t) }
        }
        return .object(o)
    }
}

// MARK: Activity

public struct NamedRef: Sendable, Hashable, Decodable {
    public var id: String
    public var name: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        name = f.str("name")
    }
}

public struct ActivityEvent: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var at: Date?
    public var agent: NamedRef?
    public var owner: UserRef?
    public var team: String
    public var runID: String?
    public var type: String
    public var tool: String
    public var action: String
    public var task: String
    public var outcome: String
    public var policy: PolicyRef?
    public var decision: String?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        at = f.date("at")
        agent = f.opt("agent")
        owner = f.opt("owner")
        team = f.str("team")
        runID = f.opt("run_id")
        type = f.str("type")
        tool = f.str("tool")
        action = f.str("action")
        task = f.opt("context", JSONValue.self)?["task"]?.string ?? ""
        outcome = f.str("outcome")
        policy = f.opt("policy")
        decision = f.opt("decision")
    }

    public var outcomeLabel: Labelled { ControlLabels.outcome(outcome) }
    public var typeLabel: String { ControlLabels.eventType(type) }
    public var ownerLabel: String {
        guard agent != nil else { return "" }
        guard let owner else { return "Unassigned" }
        return team.isEmpty ? owner.login : "\(owner.login) · \(team)"
    }
}

/// `GET /v1/activity`: the events and how many there are per outcome.
public struct ActivityPage: Sendable, Hashable, Decodable {
    public var events: [ActivityEvent]
    public var counts: [String: Int]

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        events = f.opt("events") ?? []
        counts = (f.opt("counts", [String: Double].self) ?? [:]).mapValues { Int($0) }
    }
}

/// The Activity page's filters.
public struct ActivityFilter: Sendable, Hashable {
    public var agent: String?
    public var owner: String?
    public var team: String?
    public var type: String?
    public var outcome: String?
    public var since: Date?

    public init(agent: String? = nil, owner: String? = nil, team: String? = nil, type: String? = nil, outcome: String? = nil, since: Date? = nil) {
        self.agent = agent
        self.owner = owner
        self.team = team
        self.type = type
        self.outcome = outcome
        self.since = since
    }

    var query: String {
        var q: [(String, String)] = []
        if let agent { q.append(("agent", agent)) }
        if let owner { q.append(("owner", owner)) }
        if let team, !team.isEmpty { q.append(("team", team)) }
        if let type { q.append(("type", type)) }
        if let outcome { q.append(("outcome", outcome)) }
        if let since { q.append(("since", Timestamp.format(since))) }
        q.append(("limit", "200"))
        return ControlLabels.queryString(q)
    }
}

// MARK: Approvals

public struct ControlApproval: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var kind: String
    public var status: String
    public var agent: NamedRef?
    public var owner: String?
    public var runtime: String
    public var runID: String?
    /// The task (thread) it belongs to, for a link to it.
    public var taskID: String?
    public var title: String
    public var tool: String
    public var toolName: String
    public var command: String
    public var digest: String?
    /// How it ended, in a sentence ("Approved once", "Denied: …"); nil while pending.
    public var how: String?
    public var task: String
    public var repo: String
    public var branch: String
    public var policy: ScopedPolicyRef?
    public var message: String?
    public var decidedBy: String?
    public var createdAt: Date?
    public var expiresAt: Date?
    public var decidedAt: Date?
    public var canDecide: Bool

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        kind = f.opt("kind") ?? "policy"
        status = f.str("status")
        agent = f.opt("agent")
        owner = f.opt("owner", JSONValue.self)?["login"]?.string
        runtime = f.str("runtime")
        runID = f.opt("run_id")
        taskID = f.opt("task_id")
        how = f.opt("how")
        title = f.str("title")
        tool = f.str("tool")
        toolName = f.str("tool_name")
        command = f.str("command")
        digest = f.opt("digest")
        let context = f.opt("context", JSONValue.self)
        task = context?["task"]?.string ?? ""
        repo = context?["repo"]?.string ?? ""
        branch = context?["branch"]?.string ?? ""
        policy = f.opt("policy")
        message = f.opt("message")
        decidedBy = f.opt("decided_by")
        createdAt = f.date("created_at")
        expiresAt = f.date("expires_at")
        decidedAt = f.date("decided_at")
        canDecide = f.bool("can_decide")
    }

    public var isPending: Bool { status == "pending" }
    /// Whether `command` is all there is to what's being asked. A shell command always is; a file edit is only
    /// its path here, and other tools' input is cut at 240 characters (crates/core/src/redact.rs).
    public var shownInFull: Bool {
        if toolName == "Bash" { return true }
        return !["Edit", "Write", "MultiEdit", "NotebookEdit", "Agent", "Task", PageHTML.tool].contains(toolName) && command.count < 240
    }
    /// The choices its card offers, the same as the task's thread. Only org owners add a rule
    /// for a whole repo; the agent's owner can add one for their agent.
    public func choices(isOwner: Bool) -> [ApprovalChoice] {
        ApprovalChoice.choices(held: kind == "policy", repo: isOwner && !repo.isEmpty, agent: agent != nil)
    }
    public var statusLabel: Labelled { ControlLabels.approvalStatus(status) }
    /// Where it runs, under the agent's name; nil when it would only say the name again
    /// (a discovered agent is named after its runtime and machine).
    public var runtimeNote: String? {
        runtime.isEmpty || runtime == agent?.name ? nil : runtime
    }
    /// The repository as people read it (`acme/web`); the full id goes in the tooltip.
    public var repoLabel: String { repo.isEmpty ? "" : Format.repoLabel(repo) }
    /// `sha256:7f3a…c91e`.
    public var shortDigest: String { ControlLabels.shortDigest(digest) }
}

/// `GET /v1/approvals`.
public struct ApprovalsPage: Sendable, Hashable, Decodable {
    public var approvals: [ControlApproval]
    public var pending: Int
    public var resolved: Int

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        approvals = f.opt("approvals") ?? []
        let counts = f.opt("counts", JSONValue.self)
        pending = counts?["pending"]?.int ?? 0
        resolved = counts?["resolved"]?.int ?? 0
    }
}

// MARK: Policies

public struct ControlPolicy: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var name: String
    public var description: String
    public var scope: String
    public var appliesTo: String
    public var tools: [String]
    public var category: String
    public var decision: String
    public var priority: Int
    public var active: Bool
    public var builtin: Bool
    public var edited: Bool
    public var guidance: String
    public var updatedAt: Date?
    public var updatedBy: String?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        name = f.str("name")
        description = f.str("description")
        scope = f.opt("scope") ?? "org"
        appliesTo = f.str("applies_to")
        tools = f.opt("tools") ?? []
        category = f.str("category")
        decision = f.opt("decision") ?? "deny"
        priority = f.int("priority")
        active = f.bool("active")
        builtin = f.bool("builtin")
        edited = f.bool("edited")
        guidance = f.str("guidance")
        updatedAt = f.date("updated_at")
        updatedBy = f.opt("updated_by")
    }

    public var decided: Labelled { active ? ControlLabels.decision(decision) : Labelled(ControlLabels.decision(decision).label, .off) }
    public var scopeName: String { ControlLabels.scope(scope) }
    /// "All agents", or the team, agent or repo it covers.
    public var appliesLabel: String {
        if scope == "org" || appliesTo.isEmpty { return "All agents" }
        return scope == "repo" ? Format.repoLabel(appliesTo) : appliesTo
    }
}

/// Example text for the policy form's empty fields: marked "e.g.", and about the kind of rule
/// being edited (an allow rule has nothing to tell the agent, so its guidance is left empty).
/// The web app's policyExamples says the same.
public struct PolicyExamples: Sendable, Hashable {
    public var tools: String
    public var guidance: String
    public var category: String
    public let team = "e.g. Platform"
    public let repo = "e.g. github.com/acme/api"
    public let name = "e.g. Production deploys"

    public init(decision: String) {
        switch decision {
        case "deny":
            tools = "e.g. git.push: main, release/*"
            guidance = "e.g. Open a pull request instead of pushing to main."
            category = "e.g. Push to protected branches"
        case "allow":
            tools = "e.g. shell.exec: pnpm test"
            guidance = ""
            category = "e.g. Run the test suite"
        default:
            tools = "e.g. shell.exec: psql, mysql"
            guidance = "e.g. Use the staging database while you wait."
            category = "e.g. Access production database"
        }
    }
}

/// The policy editor's form.
public struct PolicyDraft: Sendable, Hashable {
    public var name = ""
    public var description = ""
    public var scope = "org"
    public var appliesTo = ""
    /// One tool pattern per line.
    public var tools = ""
    public var category = ""
    public var decision = "require_approval"
    public var priority = 50
    public var active = true
    public var guidance = ""

    public init() {}

    public init(_ p: ControlPolicy) {
        name = p.name
        description = p.description
        scope = p.scope
        appliesTo = p.appliesTo
        tools = p.tools.joined(separator: "\n")
        category = p.category
        decision = p.decision
        priority = p.priority
        active = p.active
        guidance = p.guidance
    }

    public var toolList: [String] { tools.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }

    var json: JSONValue {
        [
            "name": .string(name.trimmingCharacters(in: .whitespaces)), "description": .string(description), "scope": .string(scope),
            "applies_to": .string(scope == "org" ? "" : appliesTo.trimmingCharacters(in: .whitespaces)),
            "tools": .array(toolList.map { .string($0) }), "category": .string(category), "decision": .string(decision),
            "priority": .number(Double(priority)), "active": .bool(active), "guidance": .string(guidance),
        ]
    }
}

/// `POST /v1/policy/evaluate`.
public struct Evaluation: Sendable, Hashable, Decodable {
    public struct Overridden: Sendable, Hashable, Decodable, Identifiable {
        public var id: String
        public var name: String
        public var priority: Int
        public var decision: String

        public init(from decoder: Decoder) throws {
            let f = try Fields(decoder)
            id = f.str("id")
            name = f.str("name")
            priority = f.int("priority")
            decision = f.str("decision")
        }
    }

    /// An active rule a real task could meet that the check left out, for want of a repo or an agent.
    public struct Unchecked: Sendable, Hashable, Decodable, Identifiable {
        public var id: String
        public var name: String
        public var priority: Int
        public var scope: String
        public var appliesTo: String

        public init(from decoder: Decoder) throws {
            let f = try Fields(decoder)
            id = f.str("id")
            name = f.str("name")
            priority = f.int("priority")
            scope = f.str("scope")
            appliesTo = f.str("applies_to")
        }
    }

    public var decision: String
    public var policy: ScopedPolicyRef?
    public var overridden: [Overridden]
    public var reason: String
    public var elapsedMs: Double
    /// The repo it was checked for, as a task there would be.
    public var repo: String?
    public var unchecked: [Unchecked]

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        decision = f.opt("decision") ?? "deny"
        policy = f.opt("policy")
        overridden = f.opt("overridden") ?? []
        reason = f.str("reason")
        elapsedMs = f.opt("elapsed_ms") ?? 0
        repo = f.opt("repo")
        unchecked = f.opt("unchecked") ?? []
    }

    /// "Not checked: … Pick a repository to check as a task there would be."
    public var uncheckedNote: String? {
        guard !unchecked.isEmpty else { return nil }
        let list = unchecked.map { "\($0.name) (priority \($0.priority), \($0.scope) \($0.scope == "repo" ? Format.repoLabel($0.appliesTo) : $0.appliesTo))" }
        let pick = unchecked.contains { $0.scope == "repo" } ? "a repository" : "an agent"
        return "Not checked: \(list.joined(separator: "; ")). Pick \(pick) to check as a task there would be."
    }

    public var decided: Labelled { ControlLabels.decision(decision) }
}

// MARK: Audit

public struct AuditRecord: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var seq: Int
    public var at: Date?
    public var actor: String
    public var actorKind: String
    public var event: String
    public var agentID: String?
    public var target: String
    public var detail: String
    /// What happened, the agent, owner, permissions, policy, approval, who decided and the outcome.
    public var data: [String: String]
    public var prevHash: String
    public var hash: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        seq = f.int("seq")
        at = f.date("at")
        actor = f.str("actor")
        actorKind = f.str("actor_kind")
        event = f.str("event")
        agentID = f.opt("agent_id")
        target = f.str("target")
        detail = f.str("detail")
        var d: [String: String] = [:]
        if case .object(let o)? = f.opt("data", JSONValue.self) {
            for (k, v) in o { if let s = v.string { d[k] = s } }
        }
        data = d
        prevHash = f.str("prev_hash")
        hash = f.str("hash")
    }

    public var actorKindLabel: String { ControlLabels.actorKind(actorKind) }
    public var shortHash: String { String(hash.prefix(6)) }
    public var shortPrev: String { String(prevHash.prefix(6)) }

    /// The Investigate panel's rows, in order.
    public var investigation: [(String, String)] {
        [("What happened", "what"), ("Agent", "agent"), ("Owner", "owner"), ("Permissions", "permissions"), ("Policy evaluated", "policy"),
         ("Approval", "approval"), ("Decided by", "decided_by"), ("Outcome", "outcome")]
            .map { ($0.0, data[$0.1] ?? "") }
    }
}

public struct AuditPage: Sendable, Hashable, Decodable {
    public var records: [AuditRecord]
    public var total: Int

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        records = f.opt("records") ?? []
        total = f.int("total")
    }
}

public struct AuditVerification: Sendable, Hashable, Decodable {
    public var intact: Bool
    public var records: Int
    public var brokenAt: Int?
    public var verifiedAt: Date?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        intact = f.bool("intact")
        records = f.int("records")
        brokenAt = f.opt("broken_at", Double.self).map { Int($0) }
        verifiedAt = f.date("verified_at")
    }
}

// MARK: Dashboard

public struct ControlSummary: Sendable, Hashable, Decodable {
    public struct Hour: Sendable, Hashable, Decodable {
        public var hour: Date?
        public var allowed: Int
        public var approval: Int
        public var denied: Int

        public init(from decoder: Decoder) throws {
            let f = try Fields(decoder)
            hour = f.date("hour")
            allowed = f.int("allowed")
            approval = f.int("approval")
            denied = f.int("denied")
        }

        public var total: Int { allowed + approval + denied }
    }

    public var agentsTotal: Int
    public var teams: Int
    public var unowned: Int
    public var running: Int
    public var waiting: Int
    public var suspended: Int
    public var pendingApprovals: Int
    public var soonestExpiry: Date?
    public var decisionsTotal: Int
    public var allowed: Int
    public var approval: Int
    public var denied: Int
    public var hours: [Hour]
    public var governedTotal: Int
    public var governed: Int
    public var noPolicy: Int
    public var unattributed: Int
    public var p95Ms: Double?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        let a = f.opt("agents", JSONValue.self)
        agentsTotal = a?["total"]?.int ?? 0
        teams = a?["teams"]?.int ?? 0
        unowned = a?["unowned"]?.int ?? 0
        running = a?["running"]?.int ?? 0
        waiting = a?["waiting"]?.int ?? 0
        suspended = a?["suspended"]?.int ?? 0
        let p = f.opt("approvals", JSONValue.self)
        pendingApprovals = p?["pending"]?.int ?? 0
        soonestExpiry = p?["soonest_expiry"]?.string.flatMap(Timestamp.parse)
        let d = f.opt("decisions_24h", JSONValue.self)
        decisionsTotal = d?["total"]?.int ?? 0
        allowed = d?["allowed"]?.int ?? 0
        approval = d?["approval"]?.int ?? 0
        denied = d?["denied"]?.int ?? 0
        hours = d?["hours"]?.decode([Hour].self) ?? []
        let g = f.opt("governed_7d", JSONValue.self)
        governedTotal = g?["total"]?.int ?? 0
        governed = g?["governed"]?.int ?? 0
        noPolicy = g?["no_policy"]?.int ?? 0
        unattributed = g?["unattributed"]?.int ?? 0
        p95Ms = f.opt("engine", JSONValue.self)?["p95_ms"]?.double
    }

    /// The share of checked actions that were governed, 0 to 100.
    public var governedPercent: Int { governedTotal == 0 ? 0 : Int((Double(governed) / Double(governedTotal) * 100).rounded()) }
}

// MARK: Labels

/// How the pages name things, as web/src/lib/sf/control.ts does.
public enum ControlLabels {
    public static func status(_ s: String) -> Labelled {
        switch s {
        case "running": Labelled("Running", .run)
        case "waiting": Labelled("Waiting on approval", .warn)
        case "suspended": Labelled("Suspended", .err)
        default: Labelled("Idle", .off)
        }
    }

    public static func risk(_ r: String) -> Labelled {
        switch r {
        case "low": Labelled("Low", .off)
        case "medium": Labelled("Medium", .warn)
        case "high": Labelled("High", .err)
        default: Labelled("Unknown", .run)
        }
    }

    public static func decision(_ d: String) -> Labelled {
        switch d {
        case "allow": Labelled("Allowed", .ok)
        case "require_approval": Labelled("Approval required", .warn)
        default: Labelled("Denied", .err)
        }
    }

    public static func outcome(_ o: String) -> Labelled {
        switch o {
        case "allowed": Labelled("Allowed", .ok)
        case "approval_required": Labelled("Approval required", .warn)
        case "denied": Labelled("Denied", .err)
        case "failed": Labelled("Failed", .err)
        case "succeeded": Labelled("Succeeded", .ok)
        case "approved": Labelled("Approved", .ok)
        case "rejected": Labelled("Denied", .err)
        case "expired": Labelled("Expired", .off)
        case "cancelled": Labelled("Cancelled", .off)
        case "started": Labelled("Started", .run)
        case "stopped": Labelled("Stopped", .off)
        case "suspended": Labelled("Suspended", .err)
        case "reactivated": Labelled("Reactivated", .ok)
        case "would_allow": Labelled("Would allow", .ok)
        case "would_need_approval": Labelled("Would need approval", .warn)
        case "would_deny": Labelled("Would deny", .err)
        default: Labelled(o.replacingOccurrences(of: "_", with: " ").capitalizedFirst, .off)
        }
    }

    public static func eventType(_ t: String) -> String {
        switch t {
        case "task_started": "Task started"
        case "task_completed": "Task completed"
        case "execution_failure": "Execution failure"
        case "tool_call": "Tool call"
        case "permission_request": "Permission request"
        case "approval_approved": "Approval"
        case "approval_rejected": "Approval denied"
        case "approval_expired": "Approval expired"
        case "approval_cancelled": "Approval cancelled"
        case "agent_suspended": "Agent suspended"
        case "agent_reactivated": "Agent reactivated"
        default: t.replacingOccurrences(of: "_", with: " ").capitalizedFirst
        }
    }

    public static func approvalStatus(_ s: String) -> Labelled {
        switch s {
        case "pending": Labelled("Pending", .warn)
        case "approved": Labelled("Approved", .ok)
        case "denied": Labelled("Denied", .err)
        case "expired": Labelled("Expired", .off)
        default: Labelled("Cancelled", .off)
        }
    }

    public static func kind(_ k: String) -> String {
        switch k {
        case "claude": "Claude Code"
        case "codex": "Codex"
        case "opencode": "opencode"
        case "antigravity": "Antigravity"
        case "custom": "Custom (API)"
        default: k
        }
    }

    public static func scope(_ s: String) -> String {
        switch s {
        case "org": "Organisation"
        case "team": "Team"
        case "agent": "Agent"
        case "repo": "Repo"
        default: s
        }
    }

    public static func actorKind(_ k: String) -> String {
        switch k {
        case "admin": "Admin"
        case "member": "Member"
        case "agent": "Agent"
        case "api_key": "API key"
        case "system": "Sidefleet"
        default: k
        }
    }

    /// `sha256:7f3a…c91e`.
    public static func shortDigest(_ d: String?) -> String {
        guard let d, !d.isEmpty else { return "" }
        let parts = d.split(separator: ":", maxSplits: 1).map(String.init)
        let (algo, hex) = parts.count == 2 ? (parts[0], parts[1]) : ("sha256", d)
        return hex.count > 10 ? "\(algo):\(hex.prefix(4))…\(hex.suffix(4))" : d
    }

    /// The outcomes the Activity page's pills filter by.
    public static let activityOutcomes: [(key: String?, label: String)] = [
        (nil, "All"), ("allowed", "Allowed"), ("approval_required", "Needs approval"), ("denied", "Denied"), ("failed", "Failed"),
        ("approved", "Approved"), ("rejected", "Denied by a person"), ("expired", "Expired"),
        ("would_need_approval", "Would need approval"), ("would_deny", "Would deny"),
    ]

    /// Outcomes the Activity page shows only once there are any: decided held calls and watch mode.
    public static let activityOptionalOutcomes: Set<String> = ["approved", "rejected", "expired", "would_need_approval", "would_deny"]

    /// The event types the Activity page filters by.
    public static let activityTypes: [String] = ["tool_call", "permission_request", "task_started", "task_completed", "execution_failure",
                                                  "approval_approved", "approval_rejected", "approval_expired", "approval_cancelled",
                                                  "agent_suspended", "agent_reactivated"]

    static func queryString(_ q: [(String, String)]) -> String {
        let allowed = CharacterSet.urlQueryAllowed.subtracting(CharacterSet(charactersIn: "&=+:"))
        return q.map { "\($0.0)=\($0.1.addingPercentEncoding(withAllowedCharacters: allowed) ?? $0.1)" }.joined(separator: "&")
    }
}

extension String {
    var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}
