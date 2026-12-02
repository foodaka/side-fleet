import Foundation
import Observation

/// The control plane's pages: what each shows and what you can do there. A port of the state in
/// web/src/routes/control/. Each page loads what it needs when it opens and refreshes on a timer.
@MainActor
@Observable
public final class ControlStore {
    public private(set) var summary: ControlSummary?
    public private(set) var agents: [ControlAgent]?
    /// The filter the agents list opens with, set by a link that leads there ("2 without an owner").
    public var agentsFilter = ""
    public private(set) var detail: AgentDetail?
    public private(set) var activity: ActivityPage?
    /// The agent page's own activity and audit history.
    public private(set) var agentActivity: [ActivityEvent] = []
    public private(set) var agentAudit: [AuditRecord] = []
    public private(set) var pending: ApprovalsPage?
    public private(set) var resolved: ApprovalsPage?
    public private(set) var policies: [ControlPolicy]?
    public private(set) var evaluation: Evaluation?
    public private(set) var audit: AuditPage?
    public private(set) var verification: AuditVerification?
    /// A key just issued (registering an agent, or a new key): shown once.
    public var freshKey: (agent: String, key: String)?
    public private(set) var busy = false

    public var activityFilter = ActivityFilter()
    public var auditQuery = ""

    @ObservationIgnored public let fleet: FleetStore
    private var api: API { fleet.api }

    public init(fleet: FleetStore) { self.fleet = fleet }

    /// Another org: forget everything.
    public func reset() {
        summary = nil
        agents = nil
        detail = nil
        activity = nil
        agentActivity = []
        agentAudit = []
        pending = nil
        resolved = nil
        policies = nil
        evaluation = nil
        audit = nil
        verification = nil
        freshKey = nil
        activityFilter = ActivityFilter()
        auditQuery = ""
    }

    /// Owners change policies, suspend and reactivate.
    public var isOwner: Bool { fleet.isOwner }

    /// What the org's plan includes, as the control plane last said (everything until it says).
    public var entitlements: Entitlements { fleet.control?.entitlements ?? .all }
    /// The modes the org can't switch to on its plan.
    public var lockedModes: Set<EnforcementMode> { entitlements.lockedModes(current: fleet.enforcement) }

    /// The sidebar shows the whole section once there's something in it.
    public var hasActivity: Bool { (fleet.control?.decisions ?? 0) > 0 || (fleet.control?.pendingApprovals ?? 0) > 0 }

    // MARK: Loading

    public func loadDashboard() async {
        async let s = try? api.controlSummary()
        async let a = try? api.controlAgents()
        async let p = try? api.controlApprovals(status: "pending")
        async let e = try? api.activity(ActivityFilter())
        let (summary, agents, pending, events) = await (s, a, p, e)
        self.summary = summary ?? self.summary
        self.agents = agents ?? self.agents
        self.pending = pending ?? self.pending
        if let events { activity = events }
    }

    public func loadAgents() async {
        do { agents = try await api.controlAgents() } catch { report("Could not load the agents", error) }
    }

    public func loadAgent(_ id: String) async {
        do {
            let d = try await api.controlAgent(id)
            detail = d
            async let ev = try? api.activity(ActivityFilter(agent: id))
            async let au = try? api.audit(agent: id)
            let (events, records) = await (ev, au)
            agentActivity = events?.events ?? []
            agentAudit = records?.records ?? []
        } catch {
            report("Could not load the agent", error)
        }
    }

    public func loadActivity() async {
        do { activity = try await api.activity(activityFilter) } catch { report("Could not load the activity", error) }
    }

    public func loadApprovals() async {
        async let p = try? api.controlApprovals(status: "pending")
        async let r = try? api.controlApprovals(status: "resolved")
        let (pending, resolved) = await (p, r)
        self.pending = pending ?? self.pending
        self.resolved = resolved ?? self.resolved
    }

    public func loadPolicies() async {
        do { policies = try await api.policies() } catch { report("Could not load the policies", error) }
    }

    public func loadAudit() async {
        async let a = try? api.audit(query: auditQuery)
        async let v = try? api.verifyAudit()
        let (page, check) = await (a, v)
        audit = page ?? audit
        verification = check ?? verification
    }

    public func verify() async {
        do { verification = try await api.verifyAudit() } catch { report("Could not check the chain", error) }
    }

    // MARK: Agents

    public func register(_ a: NewAgent) async -> Bool {
        do {
            let r = try await api.registerAgent(a)
            freshKey = (r.agent.name, r.key)
            await loadAgents()
            return true
        } catch {
            report("Could not register the agent", error)
            return false
        }
    }

    /// Signed in with the developer key, which isn't a person: claiming asks for a name.
    public var claimNeedsName: Bool { fleet.me?.user == nil }
    /// The name last claimed with, offered again.
    public var lastOwnerName: String {
        get { fleet.defaults.string(forKey: "sidefleet_owner_name") ?? "" }
        set { fleet.defaults.set(newValue, forKey: "sidefleet_owner_name") }
    }

    /// Become the agent's owner; `name` when claiming with the developer key.
    @discardableResult
    public func claim(_ id: String, name: String? = nil) async -> Bool {
        do {
            let a = try await api.claimAgent(id, name: name)
            if let name { lastOwnerName = name }
            fleet.toasts.show("You now own \(a.name)", detail: "Its actions count as attributed from here on. Recorded in the audit log.")
            await loadAgent(id)
            return true
        } catch {
            report("Could not claim the agent", error)
            return false
        }
    }

    /// Give the agent to someone: a member's id, or the name of someone without an account (org owners).
    @discardableResult
    public func assignOwner(_ id: String, to value: String) async -> Bool {
        do {
            let a = try await api.updateAgent(id, AgentEdit.ownerChange(value, members: fleet.members))
            fleet.toasts.show("\(a.owner?.login ?? "They") now own\(a.owner == nil ? "" : "s") \(a.name)", detail: "Recorded in the audit log.")
            await loadAgent(id)
            return true
        } catch {
            report("Could not assign the owner", error)
            return false
        }
    }

    @discardableResult
    public func update(_ id: String, _ changes: [String: JSONValue]) async -> Bool {
        guard !changes.isEmpty else { return true }
        do {
            _ = try await api.updateAgent(id, changes)
            fleet.toasts.show("Saved", detail: changes["team"] != nil ? "A new team changes which team policies apply. Recorded in the audit log." : nil)
            await loadAgent(id)
            return true
        } catch {
            report("Could not save", error)
            return false
        }
    }

    /// The Activity page's Owner filter: the org's owners, from its agents and from the activity
    /// shown, as (what the filter sends, the name). A member goes by id; an owner named by hand,
    /// who has no account, by name. "Unassigned" is the filter's own `unassigned`.
    public var activityOwners: [(id: String, name: String)] {
        let refs = (agents ?? []).compactMap(\.owner) + (activity?.events ?? []).compactMap(\.owner)
        var seen: [String: String] = [:]
        for r in refs { seen[r.id.isEmpty ? r.login : r.id] = r.login }
        return seen.map { (id: $0.key, name: $0.value) }.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// Repos "Try an action" can check for: the machines', and those repo rules name.
    public var evaluationRepos: [String] {
        let fromMachines = fleet.workers.flatMap { $0.capabilities.repos.map(\.key) }
        let fromRules = (policies ?? []).filter { $0.scope == "repo" && !$0.appliesTo.isEmpty }.map(\.appliesTo)
        return Array(Set(fromMachines + fromRules)).sorted()
    }

    /// Whether you may edit the agent: org owners, and its own owner.
    public func canEdit(_ a: ControlAgent) -> Bool {
        isOwner || (a.owner != nil && !(a.owner?.id.isEmpty ?? true) && a.owner?.id == fleet.me?.user?.id)
    }

    /// Suspend an agent. Returns the incident, so the sheet can say what couldn't be stopped.
    public func suspend(_ id: String, reason: String, revokeCredentials: Bool, cancelRunning: Bool) async -> Incident? {
        do {
            let r = try await api.suspendAgent(id, reason: reason, revokeCredentials: revokeCredentials, cancelRunning: cancelRunning)
            if let note = r.incident.notStopped {
                fleet.toasts.show("Suspended \(r.agent.name)", detail: note)
            } else {
                fleet.toasts.show("Suspended \(r.agent.name)", detail: "New tasks and tool calls are now refused.")
            }
            await loadAgent(id)
            await fleet.refresh(retry: false)
            return r.incident
        } catch {
            report("Could not suspend the agent", error)
            return nil
        }
    }

    public func reactivate(_ id: String) async {
        do {
            try await api.reactivateAgent(id)
            fleet.toasts.show("\(detail?.agent.name ?? "The agent") is active again", detail: "Revoked keys stay revoked until reissued.")
            await loadAgent(id)
        } catch {
            report("Could not reactivate the agent", error)
        }
    }

    public func reissueKey(_ id: String) async {
        do {
            let key = try await api.reissueAgentKey(id)
            freshKey = (detail?.agent.name ?? "", key)
        } catch {
            report("Could not issue a key", error)
        }
    }

    // MARK: Approvals

    public func decide(_ a: ControlApproval, approve: Bool) async {
        do {
            _ = try await api.decideControlApproval(a.id, approve: approve)
            fleet.toasts.show(approve ? "Approved" : "Denied", detail: "\(a.agent?.name ?? "The agent") has been told, and the decision is in the audit log.")
        } catch {
            report(approve ? "Could not approve" : "Could not deny", error)
        }
        await loadApprovals()
    }

    public func alwaysAllow(_ a: ControlApproval, scope: AlwaysScope) async {
        do {
            let r = try await api.alwaysAllow(approval: a.id, scope: scope)
            fleet.toasts.show("Approved, and allowed from now on", detail: r.policy.map { "Added the policy \($0.name)." })
        } catch {
            report("Could not allow it", error)
        }
        await loadApprovals()
    }

    // MARK: Policies

    public func setActive(_ p: ControlPolicy, _ on: Bool) async {
        do {
            _ = try await api.updatePolicy(p.id, ["active": .bool(on)])
            fleet.toasts.show("\(p.name) is \(on ? "on" : "off")", detail: "Recorded in the audit log.")
        } catch {
            report("Could not change the policy", error)
        }
        await loadPolicies()
    }

    public func save(_ id: String?, _ draft: PolicyDraft) async -> ControlPolicy? {
        do {
            let saved = if let id {
                try await api.updatePolicy(id, draft.json)
            } else {
                try await api.createPolicy(draft)
            }
            fleet.toasts.show("Saved \(saved.name)", detail: "Agents pick it up on their next tool call.")
            await loadPolicies()
            return saved
        } catch {
            report("Could not save the policy", error)
            return nil
        }
    }

    public func delete(_ p: ControlPolicy) async {
        do {
            try await api.deletePolicy(p.id)
            fleet.toasts.show("Deleted \(p.name)")
        } catch {
            report("Could not delete the policy", error)
        }
        await loadPolicies()
    }

    public func evaluate(agent: String?, repo: String? = nil, tool: String, action: String) async {
        do { evaluation = try await api.evaluate(agent: agent, repo: repo, tool: tool, action: action) } catch { report("Could not check that", error) }
    }

    /// Owners pick the org's mode; the policies follow its preset.
    public func setMode(_ mode: EnforcementMode) async {
        await fleet.setEnforcement(mode)
        await loadPolicies()
    }

    // MARK: Audit

    /// How many records an export holds (a CSV's first line is its header).
    public nonisolated static func exportedRecords(_ data: Data, format: String) -> Int {
        let lines = String(decoding: data, as: UTF8.self).split(whereSeparator: \.isNewline).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.count
        return max(0, format == "csv" ? lines - 1 : lines)
    }

    /// Say what an export saved, or that it couldn't be written.
    public func exported(_ data: Data, format: String, to file: String?, error: Error? = nil) {
        if let error { return report("Could not save the export", error) }
        guard let file else { return }
        let n = Self.exportedRecords(data, format: format)
        fleet.toasts.show("Exported \(n) record\(n == 1 ? "" : "s")", detail: "Saved as \(file).\(auditQuery.isEmpty ? "" : " Only the records matching your search.")")
    }

    public func export(format: String) async -> Data? {
        do { return try await api.exportAudit(format: format, query: auditQuery) } catch {
            report("Could not export", error)
            return nil
        }
    }

    private func report(_ title: String, _ error: Error) {
        fleet.toasts.error(title, error)
    }
}
