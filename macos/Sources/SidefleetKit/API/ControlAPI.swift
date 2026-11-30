import Foundation

// The control plane's routes (docs/API.md, "Control plane"), typed.
extension API {
    // MARK: Agents

    public func controlAgents() async throws -> [ControlAgent] { try await get("/v1/agents") }
    public func controlAgent(_ id: String) async throws -> AgentDetail { try await get("/v1/agents/\(Self.pathPart(id))") }
    public func registerAgent(_ a: NewAgent) async throws -> RegisteredAgent { try await post("/v1/agents", a.json) }

    /// Change an agent's details: any of name, description, team, environment, risk, and owner_id
    /// (a member) or owner_name (someone without an account here).
    public func updateAgent(_ id: String, _ changes: [String: JSONValue]) async throws -> ControlAgent {
        try Self.decode(try await backend.send("PATCH", "/v1/agents/\(Self.pathPart(id))", body: .object(changes)))
    }

    /// Take an agent on. The developer key isn't a person, so with it you give your name.
    public func claimAgent(_ id: String, name: String? = nil) async throws -> ControlAgent {
        if let name { return try await post("/v1/agents/\(Self.pathPart(id))/claim", ["name": .string(name)]) }
        return try await post("/v1/agents/\(Self.pathPart(id))/claim")
    }

    public func suspendAgent(_ id: String, reason: String, revokeCredentials: Bool, cancelRunning: Bool) async throws -> SuspendResult {
        try await post("/v1/agents/\(Self.pathPart(id))/suspend",
                       ["reason": .string(reason), "revoke_credentials": .bool(revokeCredentials), "cancel_running": .bool(cancelRunning)])
    }

    public func reactivateAgent(_ id: String) async throws { try await call("POST", "/v1/agents/\(Self.pathPart(id))/reactivate") }

    /// A new agent key for a registered agent, shown once.
    public func reissueAgentKey(_ id: String) async throws -> String {
        let v: JSONValue = try await post("/v1/agents/\(Self.pathPart(id))/key")
        return v["key"]?.string ?? ""
    }

    // MARK: Activity and the dashboard

    public func activity(_ filter: ActivityFilter = ActivityFilter()) async throws -> ActivityPage { try await get("/v1/activity?\(filter.query)") }
    public func controlSummary() async throws -> ControlSummary { try await get("/v1/control/summary") }

    // MARK: Approvals

    /// `pending` or `resolved`.
    public func controlApprovals(status: String) async throws -> ApprovalsPage { try await get("/v1/approvals?status=\(status)") }

    public func decideControlApproval(_ id: String, approve: Bool, message: String? = nil) async throws -> ControlApproval {
        try await post("/v1/approvals/\(id)/\(approve ? "approve" : "reject")", message.map { ["message": .string($0)] })
    }

    // MARK: Policies

    public func policies() async throws -> [ControlPolicy] { try await get("/v1/policies") }
    public func createPolicy(_ d: PolicyDraft) async throws -> ControlPolicy { try await post("/v1/policies", d.json) }

    public func updatePolicy(_ id: String, _ body: JSONValue) async throws -> ControlPolicy {
        try Self.decode(try await backend.send("PATCH", "/v1/policies/\(id)", body: body))
    }

    public func deletePolicy(_ id: String) async throws { try await call("DELETE", "/v1/policies/\(id)") }

    /// What the gateway would decide for a task of `agent` in `repo`, without acting on it. Nil
    /// agent: no agent or team rules; nil repo: no repo rules (the answer lists what it left out).
    public func evaluate(agent: String?, repo: String? = nil, tool: String, action: String) async throws -> Evaluation {
        var body: [String: JSONValue] = ["tool": .string(tool), "action": .string(action)]
        if let agent { body["agent_id"] = .string(agent) }
        if let repo { body["repo"] = .string(repo) }
        return try await post("/v1/policy/evaluate", .object(body))
    }

    // MARK: Audit

    public func audit(query: String = "", agent: String? = nil, before: Int? = nil, limit: Int = 100) async throws -> AuditPage {
        var q: [(String, String)] = [("limit", String(limit))]
        let t = query.trimmingCharacters(in: .whitespaces)
        if !t.isEmpty { q.append(("q", t)) }
        if let agent { q.append(("agent", agent)) }
        if let before { q.append(("before", String(before))) }
        return try await get("/v1/audit?\(ControlLabels.queryString(q))")
    }

    public func verifyAudit() async throws -> AuditVerification { try await get("/v1/audit/verify") }

    /// The records as a file: `csv` or `jsonl`.
    public func exportAudit(format: String, query: String = "") async throws -> Data {
        var q: [(String, String)] = [("format", format)]
        let t = query.trimmingCharacters(in: .whitespaces)
        if !t.isEmpty { q.append(("q", t)) }
        return try await backend.send("GET", "/v1/audit/export?\(ControlLabels.queryString(q))", body: nil)
    }
}
