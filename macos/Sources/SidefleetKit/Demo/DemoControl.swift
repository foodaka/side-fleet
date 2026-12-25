import Foundation

/// The demo's control plane: agents, their activity, approvals, policies and the audit log.
/// Made-up agents and work, nothing real.
struct DemoControl {
    private var agents: [[String: JSONValue]]
    private var incidents: [String: [JSONValue]] = [:]
    private var events: [JSONValue]
    private var approvals: [[String: JSONValue]]
    var pendingApprovals: Int { approvals.filter { $0["status"]?.string == "pending" }.count }
    private var policies: [[String: JSONValue]]
    private var audit: [JSONValue]
    private var nextID = 500
    private let start: Date

    private static func iso(_ d: Date) -> JSONValue { .string(Timestamp.format(d)) }

    /// The suspended agent of this kind on that machine, for a task that would wait for it.
    func suspended(worker: String, kind: String) -> [String: JSONValue]? {
        agents.first { $0["worker_id"]?.string == worker && $0["kind"]?.string == kind && $0["status"]?.string == "suspended" }
    }

    init(now: Date) {
        start = now
        func ago(_ minutes: Double) -> JSONValue { Self.iso(now.addingTimeInterval(-minutes * 60)) }
        func agent(_ id: String, _ name: String, _ desc: String, kind: String, owner: (String, String)?, team: String, model: String, runtime: String,
                   host: String, worker: String?, env: String, risk: String, source: String, status: String, pending: Int = 0, creds: [String] = [],
                   minutes: Double, created: Double) -> [String: JSONValue] {
            [
                "id": .string(id), "name": .string(name), "description": .string(desc), "kind": .string(kind),
                "provider": .string(kind == "codex" ? "OpenAI" : "Anthropic"), "model": .string(model), "runtime": .string(runtime), "host": .string(host),
                "worker_id": worker.map { .string($0) } ?? .null, "environment": .string(env), "team": .string(team),
                "owner": owner.map { ["id": .string($0.0), "login": .string($0.1)] } ?? .null, "risk": .string(risk), "source": .string(source),
                "status": .string(status), "pending_approvals": .number(Double(pending)), "credentials": .array(creds.map { .string($0) }),
                "can_cancel": .bool(source == "discovered"), "suspension": .null, "created_at": ago(created), "last_active_at": ago(minutes),
            ]
        }
        agents = [
            agent("ag-mac-claude", "Claude Code on mac-mini", "Runs the storefront and CLI tasks on the office Mac mini.", kind: "claude", owner: ("u-ada", "ada"),
                  team: "Platform", model: "claude-opus-5-5", runtime: "Sidefleet worker", host: "mac-mini", worker: "mac-mini", env: "Development", risk: "medium",
                  source: "discovered", status: "running", minutes: 0.2, created: 60 * 24 * 40),
            agent("ag-vps-claude", "Claude Code on hetzner-vps", "Payments work on the build server.", kind: "claude", owner: ("u-grace", "grace"), team: "Payments",
                  model: "claude-sonnet-5-5", runtime: "Sidefleet worker", host: "hetzner-vps", worker: "hetzner-vps", env: "Staging, Production", risk: "high",
                  source: "discovered", status: "waiting", pending: 1, minutes: 4, created: 60 * 24 * 21),
            agent("ag-mac-codex", "Codex on mac-mini", "Discovered from mac-mini. Nobody has claimed it yet.", kind: "codex", owner: nil, team: "", model: "gpt-6-luna",
                  runtime: "Sidefleet worker", host: "mac-mini", worker: "mac-mini", env: "", risk: "unknown", source: "discovered", status: "idle",
                  minutes: 60 * 26, created: 60 * 24 * 2),
            agent("ag-triage", "support-triage-bot", "Labels and routes incoming support tickets and drafts first replies.", kind: "custom", owner: ("u-linus", "linus"),
                  team: "Support", model: "claude-haiku-5-5", runtime: "Kubernetes", host: "k8s-agents", worker: nil, env: "Production", risk: "medium",
                  source: "registered", status: "waiting", pending: 1, creds: ["SIDEFLEET_AGENT_KEY (sfk_8a2c…)"], minutes: 1, created: 60 * 24 * 60),
            agent("ag-backfill", "data-backfill", "Backfills ledger data after schema changes.", kind: "custom", owner: ("u-grace", "grace"), team: "Payments",
                  model: "claude-opus-5-5", runtime: "Kubernetes", host: "k8s-agents", worker: nil, env: "Production", risk: "high", source: "registered",
                  status: "suspended", minutes: 11, created: 60 * 24 * 22),
        ]
        agents[4]["suspension"] = ["at": ago(66), "by": "ada", "reason": "Unexpected writes to the ledger_entries table."]
        incidents["ag-backfill"] = [[
            "id": "inc-1", "suspended_at": ago(66), "suspended_by": "ada", "reason": "Unexpected writes to the ledger_entries table.",
            "revoked": ["SIDEFLEET_AGENT_KEY (sfk_31f0…)"], "cancelled_runs": 0, "cancelled_approvals": 0,
            "not_stopped": "Not possible: data-backfill runs outside a Sidefleet worker. Its next call through the gateway is denied, but the process keeps running until someone stops it on k8s-agents.",
            "reactivated_at": .null, "reactivated_by": .null,
        ]]
        func event(_ id: String, _ minutes: Double, _ agent: Int, _ type: String, _ tool: String, _ action: String, _ outcome: String,
                   policy: String? = nil, decision: String? = nil, task: String = "") -> JSONValue {
            let a = Self.agentsSeed[agent]
            return [
                "id": .string(id), "at": ago(minutes), "agent": ["id": .string(a.id), "name": .string(a.name)],
                "owner": a.owner.map { ["id": .string("u-\($0)"), "login": .string($0)] } ?? .null, "team": .string(a.team), "run_id": .null,
                "type": .string(type), "tool": .string(tool), "action": .string(action), "context": ["task": .string(task)], "outcome": .string(outcome),
                "policy": policy.map { ["id": .string("pol-\($0.lowercased().replacingOccurrences(of: " ", with: "-"))"), "name": .string($0)] } ?? .null,
                "decision": decision.map { .string($0) } ?? .null, "metadata": .object([:]),
            ]
        }
        events = [
            event("ev-1", 4, 1, "permission_request", "shell.exec", "psql \"$PROD_DB\" -f migrations/0142_split_invoice_lines.sql", "approval_required",
                  policy: "Production data access", decision: "require_approval", task: "Split invoice lines into their own table"),
            event("ev-2", 5, 0, "tool_call", "fs.write", "src/routes/orders/index.ts", "allowed", policy: "Project workspace", decision: "allow",
                  task: "Move order routes to the new router"),
            event("ev-3", 6, 3, "permission_request", "secrets.read", "ZENDESK_API_TOKEN", "approval_required", policy: "External credentials",
                  decision: "require_approval", task: "Triage the overnight ticket queue"),
            event("ev-4", 9, 0, "tool_call", "shell.exec", "pnpm test --filter checkout --repeat 20", "allowed", policy: "Shell in worktree", decision: "allow",
                  task: "Move order routes to the new router"),
            event("ev-5", 14, 0, "tool_call", "git.push", "git push origin main", "denied", policy: "Push to protected branches", decision: "deny",
                  task: "Move order routes to the new router"),
            event("ev-6", 20, 0, "task_started", "task", "Move order routes to the new router", "started"),
            event("ev-7", 66, 4, "agent_suspended", "admin", "ada: Unexpected writes to the ledger_entries table.", "suspended"),
            event("ev-8", 67, 4, "tool_call", "database.write", "DELETE FROM ledger_entries WHERE batch_id = 8812", "denied",
                  policy: "Destructive production ops", decision: "deny", task: "Backfill ledger batch 8812"),
            event("ev-9", 90, 2, "execution_failure", "task", "pnpm docs:build exited with code 1", "failed", task: "Keep the docs in step"),
            event("ev-10", 150, 1, "approval_approved", "shell.exec", "fastlane ios upload --build 4.18.0 (approved by ada)", "approved",
                  policy: "Production deploys", task: "Upload build 4.18.0"),
        ]
        func approval(_ id: String, agent: Int, status: String, title: String, command: String, tool: String, digest: String, task: String, repo: String,
                      branch: String, policy: (String, String, Int)?, minutes: Double, decidedBy: String? = nil, taskID: String? = nil) -> [String: JSONValue] {
            let a = Self.agentsSeed[agent]
            return [
                "id": .string(id), "kind": policy == nil ? "ask" : "policy", "status": .string(status), "agent": ["id": .string(a.id), "name": .string(a.name)],
                "owner": a.owner.map { ["login": .string($0)] } ?? .null, "runtime": .string(a.runtime), "run_id": .null, "title": .string(title),
                "tool": .string(tool), "tool_name": "Bash", "command": .string(command), "digest": .string(digest),
                "context": ["task": .string(task), "repo": .string(repo), "branch": .string(branch)],
                "policy": policy.map { ["id": .string($0.0), "name": .string($0.1), "scope": "org", "priority": .number(Double($0.2))] } ?? .null,
                "message": .null, "decided_by": decidedBy.map { .string($0) } ?? .null, "created_at": ago(minutes),
                "task_id": taskID.map { .string($0) } ?? .null,
                "how": status == "approved" ? "Approved once" : status == "denied" ? "Denied" : .null,
                "expires_at": Self.iso(now.addingTimeInterval((30 - minutes) * 60)), "decided_at": decidedBy == nil ? .null : ago(minutes - 2),
                "can_decide": .bool(status == "pending"),
            ]
        }
        approvals = [
            // The demo-ledger task's hold, so "Open the task" leads to it.
            approval("ap-1", agent: 1, status: "pending", title: "Access production database",
                     command: "psql \"$PROD_DB\" -c \"select count(*) from ledger_entries where batch_id is null\"",
                     tool: "shell.exec", digest: "sha256:7f3a2b91e04c5d8f6a1b2c3d4e5f60718293a4b5c6d7e8f9011223344556c91e",
                     task: "Backfill the ledger batches after the schema change", repo: "github.com/acme/storefront", branch: "sidefleet/3b9d0a12",
                     policy: ("pol-production-data-access", "Production data access", 10), minutes: 4, taskID: "demo-ledger"),
            // The demo-rate task's "Ask me": no policy behind it.
            approval("ap-5", agent: 1, status: "pending", title: "Run a command", command: "pnpm test src/routes/webhooks.test.ts", tool: "shell.exec",
                     digest: "sha256:19c4d0b719c4d0b719c4d0b719c4d0b719c4d0b719c4d0b719c4d0b719c4d0b7", task: "Add rate limiting to the public webhook endpoint",
                     repo: "github.com/acme/storefront", branch: "sidefleet/71ab03fe", policy: nil, minutes: 1, taskID: "demo-rate"),
            approval("ap-2", agent: 3, status: "pending", title: "Access external credentials", command: "secrets.read ZENDESK_API_TOKEN", tool: "secrets.read",
                     digest: "sha256:e402aa31e402aa31e402aa31e402aa31e402aa31e402aa31e402aa31e402aa31", task: "Triage the overnight ticket queue", repo: "",
                     branch: "", policy: ("pol-external-credentials", "External credentials", 15), minutes: 6),
            approval("ap-3", agent: 0, status: "denied", title: "Source control", command: "git push --force origin main", tool: "git.push",
                     digest: "sha256:a7d211f0a7d211f0a7d211f0a7d211f0a7d211f0a7d211f0a7d211f0a7d211f0", task: "Move order routes to the new router",
                     repo: "github.com/acme/storefront", branch: "sidefleet/77b3d0aa", policy: ("pol-push-to-protected-branches", "Push to protected branches", 5),
                     minutes: 40, decidedBy: "ada"),
            approval("ap-4", agent: 1, status: "approved", title: "Deploy to production", command: "fastlane ios upload --build 4.18.0", tool: "deploy.fastlane",
                     digest: "sha256:5c019b2e5c019b2e5c019b2e5c019b2e5c019b2e5c019b2e5c019b2e5c019b2e", task: "Upload build 4.18.0",
                     repo: "github.com/acme/storefront", branch: "sidefleet/4e61fe7e", policy: ("pol-production-deploys", "Production deploys", 20),
                     minutes: 150, decidedBy: "ada"),
        ]
        policies = Self.seededPolicies(now: now)
        audit = Self.seededAudit(now: now)
    }

    /// What the events and approvals above refer to: id, name, owner, team, runtime.
    private static let agentsSeed: [(id: String, name: String, owner: String?, team: String, runtime: String)] = [
        ("ag-mac-claude", "Claude Code on mac-mini", "ada", "Platform", "Claude Code on mac-mini"),
        ("ag-vps-claude", "Claude Code on hetzner-vps", "grace", "Payments", "Claude Code on hetzner-vps"),
        ("ag-mac-codex", "Codex on mac-mini", nil, "", "Codex on mac-mini"),
        ("ag-triage", "support-triage-bot", "linus", "Support", "Custom agent on k8s-agents"),
        ("ag-backfill", "data-backfill", "grace", "Payments", "Custom agent on k8s-agents"),
    ]

    private static func seededPolicies(now: Date) -> [[String: JSONValue]] {
        let seeds: [(String, String, String, [String], String, String, Int, String)] = [
            ("destructive", "Destructive production ops", "Blocks deletes, drops and truncates against production data.",
             ["database.write: DELETE, DROP, TRUNCATE", "shell.exec: terraform destroy"], "Delete production data", "deny", 1,
             "deleting or dropping data isn't allowed; change the query so it only reads, or ask a person to run it."),
            ("protected_branches", "Push to protected branches", "Agents open pull requests. They never push to main or release branches.",
             ["git.push: main, master, release/*"], "Source control", "deny", 5, "pushing to main isn't allowed; push the task branch and open a pull request instead."),
            ("production_data", "Production data access", "Any read or write against a production database needs a human.",
             ["database.query", "shell.exec: psql, mysql"], "Access production database", "require_approval", 10,
             "querying a production database needs a person's OK; wait for it, or use a local or staging database."),
            ("credentials", "External credentials", "Reading a secret Sidefleet does not manage needs approval every time.", ["secrets.read"],
             "Access external credentials", "require_approval", 15, "reading a secret needs a person's OK; wait for it, or work without the credential."),
            ("deploys", "Production deploys", "Deploying to production needs sign-off.", ["deploy.*", "shell.exec: terraform apply"], "Deploy to production",
             "require_approval", 20, "deploying needs a person's OK; wait for it, or stop at a plan or a dry run."),
            ("task_branches", "Push task branches", "Agents may push the branches they work on.", ["git.push"], "Source control", "allow", 60, ""),
            ("shell", "Shell in worktree", "Shell commands run inside the task worktree.", ["shell.exec"], "Execute shell commands", "allow", 90, ""),
            ("housekeeping", "Agent housekeeping", "To-do lists, plans, subagents and the agent's own background shells.", ["agent.*"], "Agent bookkeeping", "allow", 95, ""),
            ("web", "Web access", "Fetching pages and searching the web.", ["net.fetch"], "Network access", "allow", 96, ""),
            ("mcp", "MCP tools", "Tools from MCP servers reach other systems.", ["mcp.*"], "Third-party tools", "allow", 97, ""),
            ("workspace", "Project workspace", "Read files anywhere and write inside the task repository checkout.", ["fs.read", "fs.write"],
             "Read and create project files", "allow", 100, ""),
            ("temp", "Temporary files", "Scratch files such as screenshots in the temporary folder.", ["fs.write.outside: /tmp/*, /private/tmp/*, /var/folders/*"],
             "Read and create project files", "allow", 105, ""),
            ("outside", "Writes outside the worktree", "Files written outside the task's checkout are recorded, not stopped.", ["fs.write.outside"],
             "Write files elsewhere", "allow", 110, ""),
            ("default_deny", "Default deny", "Anything no other policy allows is denied, including when evaluation is unavailable.", ["*"], "Everything else", "deny",
             1000, "no rule allows this action; do it another way, or ask a person to add a rule for it."),
        ]
        return seeds.map { s in
            [
                "id": .string("pol-\(s.1.lowercased().replacingOccurrences(of: " ", with: "-"))"), "name": .string(s.1), "description": .string(s.2),
                "scope": "org", "applies_to": "", "tools": .array(s.3.map { .string($0) }), "category": .string(s.4), "decision": .string(s.5),
                "priority": .number(Double(s.6)), "active": true, "builtin": .bool(s.0 == "default_deny"), "edited": false, "guidance": .string(s.7),
                "updated_at": iso(now.addingTimeInterval(-3 * 86_400)), "updated_by": "Sidefleet",
            ]
        }
    }

    private static func hash(_ n: Int) -> String {
        // Made-up but stable: what a SHA-256 looks like, not one.
        var h = UInt64(n) &* 0x9E37_79B9_7F4A_7C15
        var out = ""
        for _ in 0..<4 {
            h ^= h >> 31
            h = h &* 0xBF58_476D_1CE4_E5B9
            out += String(format: "%016llx", h)
        }
        return out
    }

    private static func seededAudit(now: Date) -> [JSONValue] {
        let rows: [(Double, String, String, String, String?, String, String, [String: String])] = [
            (60 * 24 * 3, "Sidefleet", "system", "policy.seeded", nil, "Default policies", "14 policies, default deny at priority 1000",
             ["what": "The org got Sidefleet's default policies.", "agent": "Every agent", "owner": "Not applicable", "permissions": "Defaults: workspace and shell allowed, production access held for approval, the rest denied", "policy": "All default policies", "approval": "Not applicable", "decided_by": "Sidefleet", "outcome": "Live from the next tool call"]),
            (60 * 24 * 3, "ada", "admin", "enforcement.changed", nil, "Enforcement mode", "Off → Balanced",
             ["what": "ada set the org's enforcement mode to Balanced.", "agent": "Every agent", "owner": "Not applicable", "permissions": "Destructive actions blocked; production needs approval", "policy": "Preset policies", "approval": "Not applicable", "decided_by": "ada", "outcome": "Live from the next task"]),
            (60 * 24 * 2, "Sidefleet", "system", "agent.registered", "ag-mac-codex", "Codex on mac-mini", "Discovered: Codex on machine mac-mini",
             ["what": "Sidefleet found a new agent on a connected machine and added it to the inventory.", "agent": "Codex on mac-mini (ag-mac-codex)", "owner": "Unassigned", "permissions": "Organisation policies", "policy": "Assigned: organisation policies", "approval": "Not applicable", "decided_by": "Sidefleet", "outcome": "Registered; its actions are unattributed until someone claims it"]),
            (150, "ada", "admin", "approval.approved", "ag-vps-claude", "Claude Code on hetzner-vps", "fastlane ios upload --build 4.18.0",
             ["what": "A held fastlane call was approved.", "agent": "Claude Code on hetzner-vps (ag-vps-claude)", "owner": "grace, Payments", "permissions": "Production deploys: approval required", "policy": "Production deploys", "approval": "Required, approved once for sha256:5c01…9b2e", "decided_by": "ada", "outcome": "Released to the agent; it runs exactly this action"]),
            (67, "data-backfill", "agent", "policy.denied", "ag-backfill", "data-backfill", "DELETE FROM ledger_entries WHERE batch_id = 8812",
             ["what": "The agent tried database.write (database.write). The gateway refused it.", "agent": "data-backfill (ag-backfill)", "owner": "grace, Payments", "permissions": "Delete production data: denied", "policy": "Destructive production ops (organisation, priority 1)", "approval": "Not applicable, denied outright", "decided_by": "Policy engine", "outcome": "Blocked before execution"]),
            (66, "ada", "admin", "agent.suspended", "ag-backfill", "data-backfill", "Unexpected writes to the ledger_entries table.",
             ["what": "ada suspended the agent.", "agent": "data-backfill (ag-backfill)", "owner": "grace, Payments", "permissions": "Every call now denied: agent suspended", "policy": "None (administrative action)", "approval": "Not applicable", "decided_by": "ada", "outcome": "New tasks and tool calls blocked at the gateway"]),
            (66, "ada", "admin", "credential.revoked", "ag-backfill", "data-backfill", "SIDEFLEET_AGENT_KEY (sfk_31f0…) revoked",
             ["what": "Sidefleet-managed credentials were revoked as part of a suspension.", "agent": "data-backfill (ag-backfill)", "owner": "grace, Payments", "permissions": "All access withdrawn", "policy": "None (administrative action)", "approval": "Not applicable", "decided_by": "ada", "outcome": "Invalid from now; reissue to use again"]),
            (40, "ada", "admin", "approval.rejected", "ag-mac-claude", "Claude Code on mac-mini", "git push --force origin main",
             ["what": "A held Bash call was rejected.", "agent": "Claude Code on mac-mini (ag-mac-claude)", "owner": "ada, Platform", "permissions": "Push to protected branches: approval required", "policy": "Push to protected branches", "approval": "Required, rejected", "decided_by": "ada", "outcome": "Not executed"]),
            (14, "Claude Code on mac-mini", "agent", "policy.denied", "ag-mac-claude", "Claude Code on mac-mini", "git push origin main",
             ["what": "The agent tried git.push (Bash). The gateway refused it.", "agent": "Claude Code on mac-mini (ag-mac-claude)", "owner": "ada, Platform", "permissions": "Source control: denied", "policy": "Push to protected branches (organisation, priority 5)", "approval": "Not applicable, denied outright", "decided_by": "Policy engine", "outcome": "Blocked before execution"]),
            (6, "support-triage-bot", "agent", "approval.requested", "ag-triage", "support-triage-bot", "secrets.read ZENDESK_API_TOKEN",
             ["what": "The agent asked to run secrets.read. The gateway held the call.", "agent": "support-triage-bot (ag-triage)", "owner": "linus, Support", "permissions": "External credentials: approval required", "policy": "External credentials (organisation, priority 15)", "approval": "Required, pending, bound to sha256:e402…aa31", "decided_by": "Not decided yet", "outcome": "Held at the execution gateway"]),
            (4, "Claude Code on hetzner-vps", "agent", "approval.requested", "ag-vps-claude", "Claude Code on hetzner-vps", "psql \"$PROD_DB\" -f migrations/0142_split_invoice_lines.sql",
             ["what": "The agent asked to run Bash. The gateway held the call.", "agent": "Claude Code on hetzner-vps (ag-vps-claude)", "owner": "grace, Payments", "permissions": "Production data access: approval required", "policy": "Production data access (organisation, priority 10)", "approval": "Required, pending, bound to sha256:7f3a…c91e", "decided_by": "Not decided yet", "outcome": "Held at the execution gateway"]),
        ]
        var out: [JSONValue] = []
        var prev = String(repeating: "0", count: 64)
        for (i, r) in rows.enumerated() {
            let h = hash(i + 1)
            out.append([
                "id": .string("au-\(i + 1)"), "seq": .number(Double(i + 1)), "at": iso(now.addingTimeInterval(-r.0 * 60)), "actor": .string(r.1),
                "actor_kind": .string(r.2), "event": .string(r.3), "agent_id": r.4.map { .string($0) } ?? .null, "target": .string(r.5), "detail": .string(r.6),
                "data": .object(r.7.mapValues { .string($0) }), "prev_hash": .string(prev), "hash": .string(h),
            ])
            prev = h
        }
        return out.reversed()
    }

    private func encode(_ v: JSONValue) throws -> Data { try JSONEncoder().encode(v) }

    private func agentJSON(_ a: [String: JSONValue]) -> JSONValue {
        var a = a
        let id = a["id"]?.string ?? ""
        let pending = approvals.filter { $0["status"]?.string == "pending" && $0["agent"]?["id"]?.string == id }.count
        a["pending_approvals"] = .number(Double(pending))
        if a["status"]?.string != "suspended" {
            if pending > 0 { a["status"] = "waiting" } else if a["status"]?.string == "waiting" { a["status"] = "running" }
        }
        return .object(a)
    }

    private func query(_ q: String, _ key: String) -> String? {
        q.split(separator: "&").first { $0.hasPrefix("\(key)=") }.map { String($0.dropFirst(key.count + 1)).removingPercentEncoding ?? "" }
    }

    /// The permissions an agent page shows, decided as the default policies would.
    private func permissions(_ suspended: Bool) -> JSONValue {
        let rows: [(String, String, String, String)] = [
            ("Read project files", "fs.read", "allow", "Project workspace"), ("Create and edit local files", "fs.write", "allow", "Project workspace"),
            ("Run shell commands", "shell.exec", "allow", "Shell in worktree"), ("Access production database", "database.query", "require_approval", "Production data access"),
            ("Deploy to production", "deploy.*", "require_approval", "Production deploys"), ("Delete production data", "database.write", "deny", "Destructive production ops"),
            ("Read external credentials", "secrets.read", "require_approval", "External credentials"), ("Push to protected branches", "git.push", "deny", "Push to protected branches"),
        ]
        return .array(rows.map { r in
            suspended
                ? ["action": .string(r.0), "tool": .string(r.1), "decision": "deny", "policy": .null, "source": "Agent suspended"]
                : ["action": .string(r.0), "tool": .string(r.1), "decision": .string(r.2), "policy": ["id": .string("pol-x"), "name": .string(r.3)], "source": .string(r.3)]
        })
    }

    private mutating func record(_ actor: String, _ event: String, agent: String?, target: String, detail: String, what: String, now: Date) {
        nextID += 1
        let seq = (audit.first?["seq"]?.int ?? 0) + 1
        let prev = audit.first?["hash"]?.string ?? String(repeating: "0", count: 64)
        let rec: JSONValue = [
            "id": .string("au-\(nextID)"), "seq": .number(Double(seq)), "at": Self.iso(now), "actor": .string(actor), "actor_kind": "admin",
            "event": .string(event), "agent_id": agent.map { .string($0) } ?? .null, "target": .string(target), "detail": .string(detail),
            "data": ["what": .string(what), "decided_by": .string(actor), "outcome": "Live from the next tool call"], "prev_hash": .string(prev), "hash": .string(Self.hash(seq + 1000)),
        ]
        audit.insert(rec, at: 0)
    }

    /// The held calls that are also in a task's thread: (here, the task, there).
    static let threadApprovals = [("ap-1", "demo-ledger", "approval-ledger"), ("ap-5", "demo-rate", "approval-1")]

    /// Answered in its thread, so it's no longer pending here either.
    mutating func settle(thread run: String, approved: Bool, now: Date) {
        guard let id = Self.threadApprovals.first(where: { $0.1 == run })?.0,
              let i = approvals.firstIndex(where: { $0["id"]?.string == id && $0["status"]?.string == "pending" }) else { return }
        approvals[i]["status"] = approved ? "approved" : "denied"
        approvals[i]["decided_by"] = "ada"
        approvals[i]["decided_at"] = Self.iso(now)
        approvals[i]["can_decide"] = false
        approvals[i]["how"] = approved ? "Approved once" : "Denied"
    }

    /// Answers the control plane's routes, or nil for anything else.
    mutating func handle(_ method: String, _ seg: [String], query q: String, body: JSONValue?, now: Date, mode: String) throws -> Data? {
        guard seg.count >= 2, seg[0] == "v1" else { return nil }
        switch (method, seg[1], seg.count) {
        case ("GET", "agents", 2):
            return try encode(.array(agents.map(agentJSON)))
        case ("POST", "agents", 2):
            let name = body?["name"]?.string?.trimmingCharacters(in: .whitespaces) ?? ""
            guard !name.isEmpty else { throw APIError.status(400, "an agent needs a name") }
            nextID += 1
            let id = "ag-\(nextID)"
            let key = "sfk_demo\(nextID)notarealkey0000000000000000"
            var a = agents[3]
            a["id"] = .string(id)
            a["name"] = .string(name)
            a["description"] = body?["description"] ?? ""
            a["team"] = body?["team"] ?? ""
            a["runtime"] = body?["runtime"] ?? "External"
            a["host"] = body?["host"] ?? ""
            a["model"] = body?["model"] ?? ""
            a["risk"] = body?["risk"] ?? "unknown"
            a["owner"] = ["id": .string(DemoTeam.userID), "login": "ada"]
            a["status"] = "idle"
            a["credentials"] = .array([.string("SIDEFLEET_AGENT_KEY (\(key.prefix(8))…)")])
            a["created_at"] = Self.iso(now)
            a["last_active_at"] = .null
            agents.append(a)
            record("ada", "agent.registered", agent: id, target: name, detail: "External agent", what: "A new agent was registered through the API.", now: now)
            return try encode(["agent": agentJSON(a), "key": .string(key)])
        case (_, "agents", 3...):
            guard let i = agents.firstIndex(where: { $0["id"]?.string == seg[2] }) else { throw APIError.status(404, "agent not found") }
            let id = seg[2]
            let name = agents[i]["name"]?.string ?? ""
            switch (method, seg.count > 3 ? seg[3] : "") {
            case ("GET", ""):
                let suspended = agents[i]["status"]?.string == "suspended"
                let assigned = policies.filter { $0["active"]?.bool == true }.map { p -> JSONValue in
                    ["id": p["id"] ?? .null, "name": p["name"] ?? .null, "priority": p["priority"] ?? .null, "scope": p["scope"] ?? .null, "decision": p["decision"] ?? .null]
                }
                return try encode(["agent": agentJSON(agents[i]), "permissions": permissions(suspended), "policies": .array(assigned),
                                   "incidents": .array(incidents[id] ?? [])])
            case ("PATCH", ""):
                for k in ["name", "description", "team", "environment", "risk"] { if let v = body?[k] { agents[i][k] = v } }
                // A member by id, or someone without an account by name, as the control plane takes it.
                if let o = body?["owner_id"]?.string {
                    guard let m = DemoTeam.members.first(where: { $0["id"]?.string == o }) else { throw APIError.status(400, "the owner must be a member of this org") }
                    agents[i]["owner"] = ["id": .string(o), "login": m["login"] ?? ""]
                } else if let n = body?["owner_name"]?.string {
                    guard !n.trimmingCharacters(in: .whitespaces).isEmpty else { throw APIError.status(400, "an owner needs a name") }
                    agents[i]["owner"] = ["id": .null, "login": .string(n)]
                }
                if body?["owner_id"] != nil || body?["owner_name"] != nil {
                    if body?["description"] == nil, let d = agents[i]["description"]?.string {
                        agents[i]["description"] = .string(d.replacingOccurrences(of: " Nobody has claimed it yet.", with: ""))
                    }
                    let login = agents[i]["owner"]?["login"]?.string ?? ""
                    record("ada", "agent.owner_assigned", agent: id, target: name, detail: "owner \(login)", what: "The agent got a new owner.", now: now)
                }
                return try encode(agentJSON(agents[i]))
            case ("POST", "claim"):
                guard agents[i]["owner"]?.isNull ?? true else { throw APIError.status(409, "someone already owns this agent") }
                agents[i]["owner"] = ["id": .string(DemoTeam.userID), "login": "ada"]
                agents[i]["description"] = "Runs Codex tasks on the office Mac mini."
                record("ada", "agent.owner_assigned", agent: id, target: name, detail: "owner ada", what: "The agent got a new owner.", now: now)
                return try encode(agentJSON(agents[i]))
            case ("POST", "suspend"):
                guard agents[i]["status"]?.string != "suspended" else { throw APIError.status(409, "this agent is already suspended") }
                let reason = body?["reason"]?.string.flatMap { $0.isEmpty ? nil : $0 } ?? "No reason given."
                let revoke = body?["revoke_credentials"]?.bool ?? true
                let canCancel = agents[i]["can_cancel"]?.bool ?? false
                let revoked = revoke ? (agents[i]["credentials"]?.array ?? []) : []
                var cancelled = 0
                for j in approvals.indices where approvals[j]["status"]?.string == "pending" && approvals[j]["agent"]?["id"]?.string == id {
                    approvals[j]["status"] = "cancelled"
                    approvals[j]["decided_at"] = Self.iso(now)
                    cancelled += 1
                }
                let running = agents[i]["status"]?.string == "running"
                let notStopped: JSONValue = canCancel ? .null : (running
                    ? .string("Not possible: \(name) runs outside a Sidefleet worker. Its next call through the gateway is denied, but the process keeps running until someone stops it on \(agents[i]["host"]?.string ?? "its machine").")
                    : .null)
                agents[i]["status"] = "suspended"
                agents[i]["suspension"] = ["at": Self.iso(now), "by": "ada", "reason": .string(reason)]
                if revoke { agents[i]["credentials"] = .array([]) }
                let incident: JSONValue = [
                    "id": .string("inc-\(nextID)"), "suspended_at": Self.iso(now), "suspended_by": "ada", "reason": .string(reason), "revoked": .array(revoked),
                    "cancelled_runs": .number(canCancel && running ? 1 : 0), "cancelled_approvals": .number(Double(cancelled)), "not_stopped": notStopped,
                    "reactivated_at": .null, "reactivated_by": .null,
                ]
                incidents[id, default: []].insert(incident, at: 0)
                record("ada", "agent.suspended", agent: id, target: name, detail: reason, what: "ada suspended the agent.", now: now)
                return try encode(["agent": agentJSON(agents[i]), "incident": incident])
            case ("POST", "reactivate"):
                guard agents[i]["status"]?.string == "suspended" else { throw APIError.status(409, "this agent is not suspended") }
                agents[i]["status"] = "idle"
                agents[i]["suspension"] = .null
                if var list = incidents[id], case .object(var first)? = list.first {
                    first["reactivated_at"] = Self.iso(now)
                    first["reactivated_by"] = "ada"
                    list[0] = .object(first)
                    incidents[id] = list
                }
                record("ada", "agent.reactivated", agent: id, target: name, detail: "Suspension lifted", what: "ada reactivated the agent.", now: now)
                return try encode(agentJSON(agents[i]))
            case ("POST", "key"):
                let key = "sfk_demo\(nextID)reissued00000000000000000"
                agents[i]["credentials"] = .array([.string("SIDEFLEET_AGENT_KEY (\(key.prefix(8))…)")])
                return try encode(["key": .string(key)])
            default:
                return nil
            }
        case ("GET", "activity", 2):
            var list = events
            if let a = query(q, "agent") { list = list.filter { $0["agent"]?["id"]?.string == a } }
            if let o = query(q, "owner") {
                list = list.filter { e in
                    let owner = e["owner"]
                    return o == "unassigned" ? (owner?.isNull ?? true) : owner?["id"]?.string == o || (owner?["id"]?.isNull ?? false && owner?["login"]?.string == o)
                }
            }
            if let t = query(q, "type") { list = list.filter { $0["type"]?.string == t } }
            if let team = query(q, "team"), !team.isEmpty { list = list.filter { $0["team"]?.string?.lowercased() == team.lowercased() } }
            var counts: [String: JSONValue] = [:]
            for e in list { counts[e["outcome"]?.string ?? "", default: 0] = .number((counts[e["outcome"]?.string ?? ""]?.double ?? 0) + 1) }
            if let o = query(q, "outcome") { list = list.filter { $0["outcome"]?.string == o } }
            return try encode(["events": .array(list), "counts": .object(counts)])
        case ("GET", "approvals", 2):
            let status = query(q, "status")
            let list = approvals.filter { a in
                let pending = a["status"]?.string == "pending"
                return status == "pending" ? pending : status == "resolved" ? !pending : true
            }
            let p = approvals.filter { $0["status"]?.string == "pending" }.count
            return try encode(["approvals": .array(list.map { .object($0) }), "counts": ["pending": .number(Double(p)), "resolved": .number(Double(approvals.count - p))]])
        case ("POST", "approvals", 4) where approvals.contains(where: { $0["id"]?.string == seg[2] }):
            guard let i = approvals.firstIndex(where: { $0["id"]?.string == seg[2] }) else { return nil }
            guard approvals[i]["status"]?.string == "pending" else { throw APIError.status(409, "this approval was already decided") }
            let approve = seg[3] != "reject"
            approvals[i]["status"] = approve ? "approved" : "denied"
            approvals[i]["decided_by"] = "ada"
            approvals[i]["decided_at"] = Self.iso(now)
            approvals[i]["can_decide"] = false
            let rule = "Always allow \(approvals[i]["command"]?.string?.prefix(40) ?? "")"
            approvals[i]["how"] = .string(seg[3] == "always" ? "Approved, and allowed from now on by the rule “\(rule)”." : approve ? "Approved once" : "Denied")
            let target = approvals[i]["agent"]?["name"]?.string ?? ""
            record("ada", approve ? "approval.approved" : "approval.rejected", agent: approvals[i]["agent"]?["id"]?.string, target: target,
                   detail: approvals[i]["command"]?.string ?? "", what: approve ? "A held call was approved." : "A held call was rejected.", now: now)
            if seg[3] == "always" {
                let policy: JSONValue = ["id": .string("pol-always-\(nextID)"), "name": .string("Always allow \(approvals[i]["command"]?.string?.prefix(40) ?? "")")]
                return try encode(["approval": .object(approvals[i]), "policy": policy])
            }
            return try encode(.object(approvals[i]))
        case ("GET", "policies", 2):
            return try encode(.array(policies.sorted { ($0["priority"]?.double ?? 0) < ($1["priority"]?.double ?? 0) }.map { .object($0) }))
        case ("POST", "policies", 2):
            guard let name = body?["name"]?.string, !name.isEmpty else { throw APIError.status(400, "a policy needs a name") }
            nextID += 1
            var p: [String: JSONValue] = body?.object ?? [:]
            p["id"] = .string("pol-new-\(nextID)")
            p["builtin"] = false
            p["edited"] = false
            p["updated_at"] = Self.iso(now)
            p["updated_by"] = "ada"
            policies.append(p)
            record("ada", "policy.created", agent: nil, target: name, detail: p["decision"]?.string ?? "", what: "ada created a policy.", now: now)
            return try encode(.object(p))
        case ("PATCH", "policies", 3):
            guard let i = policies.firstIndex(where: { $0["id"]?.string == seg[2] }) else { throw APIError.status(404, "policy not found") }
            let before = policies[i]["active"]?.bool
            for (k, v) in body?.object ?? [:] { policies[i][k] = v }
            policies[i]["updated_at"] = Self.iso(now)
            policies[i]["updated_by"] = "ada"
            if body?.object?.keys.contains(where: { $0 != "active" }) ?? false { policies[i]["edited"] = true }
            let toggled = before != policies[i]["active"]?.bool
            record("ada", toggled ? (policies[i]["active"]?.bool == true ? "policy.activated" : "policy.deactivated") : "policy.updated", agent: nil,
                   target: policies[i]["name"]?.string ?? "", detail: policies[i]["decision"]?.string ?? "", what: "ada changed a policy.", now: now)
            return try encode(.object(policies[i]))
        case ("DELETE", "policies", 3):
            guard let i = policies.firstIndex(where: { $0["id"]?.string == seg[2] }) else { throw APIError.status(404, "policy not found") }
            guard policies[i]["builtin"]?.bool != true else { throw APIError.status(409, "the Default deny policy can be turned off but not deleted") }
            record("ada", "policy.deleted", agent: nil, target: policies[i]["name"]?.string ?? "", detail: "", what: "ada deleted a policy.", now: now)
            policies.remove(at: i)
            return Data()
        case ("POST", "policy", 3) where seg[2] == "evaluate":
            let action = (body?["action"]?.string ?? "").lowercased()
            let tool = body?["tool"]?.string ?? ""
            func named(_ n: String) -> JSONValue {
                let p = policies.first { $0["name"]?.string == n }
                return ["id": p?["id"] ?? .null, "name": .string(n), "priority": p?["priority"] ?? .null, "scope": "org"]
            }
            let (decision, policy): (String, String) =
                action.contains("push") && action.contains("main") ? ("deny", "Push to protected branches")
                : action.contains("delete from") || action.contains("drop ") ? ("deny", "Destructive production ops")
                : action.contains("psql") || tool.hasPrefix("database") ? ("require_approval", "Production data access")
                : tool.hasPrefix("secrets") ? ("require_approval", "External credentials")
                : tool.hasPrefix("fs.") ? ("allow", "Project workspace")
                : ("allow", "Shell in worktree")
            let overridden: [JSONValue] = tool.hasPrefix("shell") && policy != "Shell in worktree"
                ? [["id": "pol-shell-in-worktree", "name": "Shell in worktree", "priority": 90, "decision": "allow"], ["id": "pol-default-deny", "name": "Default deny", "priority": 1000, "decision": "deny"]]
                : [["id": "pol-default-deny", "name": "Default deny", "priority": 1000, "decision": "deny"]]
            // As the control plane does: without a repo, a repo's rules are left out, and it says so.
            let repo = body?["repo"]?.string ?? ""
            let unchecked: [JSONValue] = repo.isEmpty
                ? policies.filter { $0["scope"]?.string == "repo" && $0["active"]?.bool == true }.map {
                    ["id": $0["id"] ?? .null, "name": $0["name"] ?? .null, "priority": $0["priority"] ?? .null, "scope": "repo", "applies_to": $0["applies_to"] ?? ""]
                }
                : []
            return try encode(["decision": .string(decision), "policy": named(policy), "overridden": .array(overridden), "actions": .array([]),
                               "reason": .string(mode == "watch" ? "Watch only: recorded, not enforced." : "Decided by \(policy)."), "elapsed_ms": 3.8,
                               "repo": repo.isEmpty ? .null : .string(repo), "unchecked": .array(unchecked)])
        case ("GET", "audit", 2):
            var list = audit
            if let term = query(q, "q")?.lowercased(), !term.isEmpty {
                list = list.filter { r in ["actor", "event", "target", "detail"].contains { (r[$0]?.string ?? "").lowercased().contains(term) } }
            }
            if let a = query(q, "agent") { list = list.filter { $0["agent_id"]?.string == a } }
            return try encode(["records": .array(list), "total": .number(Double(list.count))])
        case ("GET", "audit", 3) where seg[2] == "verify":
            return try encode(["intact": true, "records": .number(Double(audit.count)), "broken_at": .null, "head": audit.first?["hash"] ?? .null,
                               "verified_at": Self.iso(now)])
        case ("GET", "audit", 3) where seg[2] == "export":
            let csv = query(q, "format") == "csv"
            var lines: [String] = []
            for r in audit.reversed() {
                if csv {
                    let seq: String = r["seq"]?.int.map { String($0) } ?? ""
                    var fields: [String] = [seq]
                    for k in ["at", "actor", "event", "target", "hash"] { fields.append(r[k]?.string ?? "") }
                    lines.append(fields.map { f in f.contains(",") ? "\"" + f + "\"" : f }.joined(separator: ","))
                } else {
                    let data: Data = (try? JSONEncoder().encode(r)) ?? Data()
                    lines.append(String(decoding: data, as: UTF8.self))
                }
            }
            let text = (csv ? "seq,at,actor,event,target,hash\n" : "") + lines.joined(separator: "\n") + "\n"
            return Data(text.utf8)
        case ("GET", "control", 3) where seg[2] == "summary":
            return try encode(summary(now: now))
        default:
            return nil
        }
    }

    private func summary(now: Date) -> JSONValue {
        let list = agents.map(agentJSON)
        func count(_ s: String) -> Int { list.filter { $0["status"]?.string == s }.count }
        let pending = approvals.filter { $0["status"]?.string == "pending" }
        let soonest = pending.compactMap { $0["expires_at"]?.string }.min()
        let pattern = [1, 0, 0, 0, 0, 0, 1, 1, 2, 1, 2, 3, 2, 4, 3, 5, 6, 4, 5, 3, 4, 6, 5, 4]
        let denied = [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 2, 0, 0, 1, 0, 0, 1]
        let calendar = Calendar(identifier: .gregorian)
        let top = calendar.dateInterval(of: .hour, for: now)?.start ?? now
        var hours: [JSONValue] = []
        var a = 0, p = 0, d = 0
        for i in 0..<24 {
            let hour = top.addingTimeInterval(Double(i - 23) * 3600)
            let h = calendar.component(.hour, from: hour)
            let work = (8...19).contains(h) ? 1.0 : (6...21).contains(h) ? 0.55 : 0.18
            let allowed = Int(12 + 82 * work) + (i * 37) % 11
            a += allowed
            p += pattern[i]
            d += denied[i]
            hours.append(["hour": Self.iso(hour), "allowed": .number(Double(allowed)), "approval": .number(Double(pattern[i])), "denied": .number(Double(denied[i]))])
        }
        return [
            "agents": ["total": .number(Double(list.count)), "teams": 3, "unowned": .number(Double(list.filter { $0["owner"]?.isNull ?? true }.count)),
                       "running": .number(Double(count("running"))), "waiting": .number(Double(count("waiting"))), "suspended": .number(Double(count("suspended")))],
            "approvals": ["pending": .number(Double(pending.count)), "soonest_expiry": soonest.map { .string($0) } ?? .null],
            "decisions_24h": ["total": .number(Double(a + p + d)), "allowed": .number(Double(a)), "approval": .number(Double(p)), "denied": .number(Double(d)), "hours": .array(hours)],
            "governed_7d": ["total": 27723, "governed": 24118, "no_policy": 2497, "unattributed": 1108],
            "engine": ["p95_ms": 38],
        ]
    }
}
