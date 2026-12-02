import Foundation
import XCTest
@testable import SidefleetKit

/// The control plane's pages, against the demo's stand-in: everything they load decodes, and
/// what you can do there changes what they show.
final class ControlPlaneTests: XCTestCase {
    private func decode<T: Decodable>(_ v: JSONValue, _ t: T.Type = T.self) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(v))
    }

    func testOneFlaggedCommandIsEnoughForWhatYourPoliciesSaw() throws {
        func insight(checked: Int, approval: Int = 0, deny: Int = 0) throws -> ControlInsight {
            try decode(["mode": "watch", "tasks": 1, "checked": .number(Double(checked)), "would_need_approval": .number(Double(approval)),
                        "would_deny": .number(Double(deny)), "items": []])
        }
        XCTAssertTrue(try insight(checked: 1, approval: 1).worthShowing, "psql --version would have been held")
        XCTAssertTrue(try insight(checked: 1, deny: 1).worthShowing)
        XCTAssertFalse(try insight(checked: 2).worthShowing, "nothing flagged yet: a line says when the card appears")
        XCTAssertTrue(try insight(checked: 3).worthShowing)
        XCTAssertTrue(ControlInsight.pendingNote.contains("as soon as it flags a command, or after 3 commands"))
    }

    func testTheApprovalCardSaysEachThingOnce() throws {
        let held: ControlApproval = try decode([
            "id": "ap-1", "status": "pending", "kind": "policy", "agent": ["id": "ag-1", "name": "Claude Code on studio"], "runtime": "Claude Code on studio",
            "tool": "shell.exec", "tool_name": "Bash", "command": "ls", "context": ["repo": "example.invalid/qa/demo-app", "branch": "sidefleet/d29"],
        ])
        XCTAssertNil(held.runtimeNote, "the agent's name already says it")
        XCTAssertEqual(held.repoLabel, "qa/demo-app")
        var custom = held
        custom.runtime = "Kubernetes"
        XCTAssertEqual(custom.runtimeNote, "Kubernetes")
        XCTAssertEqual(ControlLabels.outcome("rejected").label, "Denied")
    }

    func testPolicyExamplesReadAsExamplesAndFitTheRule() {
        for d in ["allow", "require_approval", "deny"] {
            let e = PolicyExamples(decision: d)
            for text in [e.tools, e.guidance, e.category, e.team, e.repo, e.name] where !text.isEmpty {
                XCTAssertTrue(text.hasPrefix("e.g. "), "\(d): \(text)")
            }
        }
        XCTAssertEqual(PolicyExamples(decision: "allow").guidance, "", "an allow rule tells the agent nothing")
        XCTAssertFalse(PolicyExamples(decision: "allow").tools.contains("psql"))
        XCTAssertTrue(PolicyExamples(decision: "deny").guidance.contains("pull request"))
        XCTAssertFalse(PolicyExamples(decision: "require_approval").guidance.contains("main"), "only a rule about pushing talks about main")
    }

    func testTheApprovalsCardOffersWhatTheThreadOffers() {
        XCTAssertEqual(ApprovalChoice.choices(held: true), [.approve, .always(.repo), .always(.agent), .deny])
        XCTAssertEqual(ApprovalChoice.choices(held: true).map { $0.title(held: true) }, ["Approve once", "Always allow in this repo", "Always allow for this agent", "Deny"])
        XCTAssertEqual(ApprovalChoice.choices(held: true, repo: false), [.approve, .always(.agent), .deny], "no repo, no repo rule")
        XCTAssertEqual(ApprovalChoice.choices(held: false), [.approve, .deny], "Ask me")
        XCTAssertEqual(ApprovalChoice.approve.title(held: false), "Approve")
    }

    func testLabelsFollowThePages() {
        XCTAssertEqual(ControlLabels.status("waiting"), Labelled("Waiting on approval", .warn))
        XCTAssertEqual(ControlLabels.decision("require_approval"), Labelled("Approval required", .warn))
        XCTAssertEqual(ControlLabels.approvalStatus("denied").label, "Denied", "the same word as the thread's Deny")
        XCTAssertEqual(ControlLabels.outcome("would_deny"), Labelled("Would deny", .err))
        XCTAssertEqual(ControlLabels.outcome("something_new").label, "Something new")
        XCTAssertEqual(ControlLabels.shortDigest("sha256:7f3a2b91e04c5d8f6a1bc91e"), "sha256:7f3a…c91e")
        XCTAssertEqual(ControlLabels.eventType("tool_call"), "Tool call")
        XCTAssertEqual(ControlLabels.actorKind("system"), "Sidefleet")
    }

    func testOddOrMissingFieldsDontLoseARecord() throws {
        let a: ControlAgent = try decode(["id": "a1", "name": "bot", "owner": .null, "risk": 3])
        XCTAssertEqual(a.ownerLabel, "Unassigned")
        XCTAssertEqual(a.risk, "unknown")
        XCTAssertFalse(a.canCancel)
        XCTAssertTrue(a.cancelNote.hasPrefix("Not possible"))
        XCTAssertTrue(a.matches("BOT"))
        let s: ControlSummary = try decode(["agents": ["total": 2], "governed_7d": ["total": 4, "governed": 3]])
        XCTAssertEqual(s.agentsTotal, 2)
        XCTAssertEqual(s.governedPercent, 75)
        XCTAssertEqual(s.hours, [])
    }

    func testActivityFiltersGoInTheQuery() {
        let q = ActivityFilter(agent: "a1", team: "Pay ments", outcome: "denied").query
        XCTAssertTrue(q.contains("agent=a1"))
        XCTAssertTrue(q.contains("team=Pay%20ments"))
        XCTAssertTrue(q.contains("outcome=denied"))
        XCTAssertTrue(q.hasSuffix("limit=200"))
    }

    func testAPolicyDraftRoundTrips() throws {
        let p: ControlPolicy = try decode([
            "id": "p1", "name": "Ship", "scope": "repo", "applies_to": "github.com/acme/web", "tools": ["deploy.*", "shell.exec: terraform apply"],
            "decision": "require_approval", "priority": 20, "active": true, "guidance": "wait for it",
        ])
        let d = PolicyDraft(p)
        XCTAssertEqual(d.tools, "deploy.*\nshell.exec: terraform apply")
        XCTAssertEqual(d.json["applies_to"]?.string, "github.com/acme/web")
        XCTAssertEqual(d.json["tools"]?.array?.count, 2)
        var org = d
        org.scope = "org"
        XCTAssertEqual(org.json["applies_to"]?.string, "", "an org policy applies to everyone")
        XCTAssertEqual(p.appliesLabel, "acme/web", "a repo reads as owner/name; applies_to keeps the full identity")
    }

    @MainActor
    func testTheStoreLoadsEveryPageFromTheDemo() async throws {
        let fleet = FleetStore(api: API(backend: DemoBackend(speed: 50)), toasts: ToastCenter(), defaults: UserDefaults(suiteName: "cp-\(UUID())")!)
        let store = ControlStore(fleet: fleet)
        await store.loadDashboard()
        XCTAssertEqual(store.summary?.hours.count, 24)
        XCTAssertGreaterThan(store.summary?.decisionsTotal ?? 0, 0)
        XCTAssertEqual(store.agents?.count, 5)
        XCTAssertEqual(store.pending?.pending, 2)
        await store.loadActivity()
        XCTAssertGreaterThan(store.activity?.events.count ?? 0, 5)
        XCTAssertEqual(store.activity?.counts["denied"], 2)
        store.activityFilter.outcome = "denied"
        await store.loadActivity()
        XCTAssertEqual(store.activity?.events.count, 2)
        await store.loadPolicies()
        XCTAssertEqual(store.policies?.first?.name, "Destructive production ops")
        XCTAssertEqual(store.policies?.last?.builtin, true)
        await store.loadAudit()
        XCTAssertEqual(store.verification?.intact, true)
        XCTAssertEqual(store.audit?.records.first?.prevHash, store.audit?.records.dropFirst().first?.hash, "each record carries the one before's hash")
        XCTAssertEqual(store.audit?.records.first?.investigation.count, 8)
        // An actor has one role across every kind of record.
        let roles = Dictionary(grouping: store.audit?.records ?? [], by: \.actor).mapValues { Set($0.map(\.actorKind)) }
        XCTAssertTrue(roles.values.allSatisfy { $0.count == 1 }, "\(roles)")
    }

    @MainActor
    func testAnExportSaysWhatItSaved() async throws {
        let fleet = FleetStore(api: API(backend: DemoBackend(speed: 50)), toasts: ToastCenter(), defaults: UserDefaults(suiteName: "cp-\(UUID())")!)
        let store = ControlStore(fleet: fleet)
        await store.loadAudit()
        let total = store.audit?.records.count ?? 0
        let csvData = await store.export(format: "csv")
        let jsonlData = await store.export(format: "jsonl")
        let csv = try XCTUnwrap(csvData)
        let jsonl = try XCTUnwrap(jsonlData)
        XCTAssertEqual(ControlStore.exportedRecords(csv, format: "csv"), total, "the header isn't a record")
        XCTAssertEqual(ControlStore.exportedRecords(jsonl, format: "jsonl"), total)
        store.exported(csv, format: "csv", to: "sidefleet-audit.csv")
        XCTAssertEqual(fleet.toasts.toasts.last?.title, "Exported \(total) records")
        XCTAssertEqual(fleet.toasts.toasts.last?.detail, "Saved as sidefleet-audit.csv.")
        let before = fleet.toasts.toasts.count
        store.exported(csv, format: "csv", to: nil)
        XCTAssertEqual(fleet.toasts.toasts.count, before, "cancelled: nothing to say")
    }

    @MainActor
    func testActivityFiltersByOwnerOrNoOwner() async throws {
        let fleet = FleetStore(api: API(backend: DemoBackend(speed: 50)), toasts: ToastCenter(), defaults: UserDefaults(suiteName: "cp-\(UUID())")!)
        let store = ControlStore(fleet: fleet)
        await store.loadAgents()
        await store.loadActivity()
        XCTAssertEqual(store.activityOwners.map(\.name), ["ada", "grace", "linus"], "every owner, not just Anyone")
        store.activityFilter.owner = "u-grace"
        await store.loadActivity()
        let grace = try XCTUnwrap(store.activity?.events)
        XCTAssertFalse(grace.isEmpty)
        XCTAssertTrue(grace.allSatisfy { $0.owner?.login == "grace" })
        // Someone named by hand goes by name.
        await store.assignOwner("ag-mac-codex", to: "Riley")
        await store.loadAgents()
        XCTAssertTrue(store.activityOwners.contains { $0.id == "Riley" && $0.name == "Riley" })
        store.activityFilter.owner = "unassigned"
        await store.loadActivity()
        XCTAssertTrue(store.activity?.events.allSatisfy { $0.owner == nil } ?? false)
    }

    @MainActor
    func testAnOwnerIsAMemberOrANameAndTheChangeIsAudited() async throws {
        let fleet = FleetStore(api: API(backend: DemoBackend(speed: 50)), toasts: ToastCenter(), defaults: UserDefaults(suiteName: "cp-\(UUID())")!)
        await fleet.refresh()
        let store = ControlStore(fleet: fleet)
        XCTAssertFalse(store.claimNeedsName, "signed in as a person")
        await store.loadAgent("ag-mac-codex")
        let a = try XCTUnwrap(store.detail?.agent)
        XCTAssertNil(a.owner)
        XCTAssertTrue(store.canEdit(a), "org owners edit any agent")

        // The Edit sheet sends only what changed, and the owner only for org owners.
        var edit = AgentEdit(a)
        XCTAssertEqual(edit.owner, "")
        XCTAssertEqual(edit.changes(from: a, members: fleet.members, isOrgOwner: true), [:])
        edit.owner = "u-grace"
        edit.team = " Platform "
        XCTAssertEqual(edit.changes(from: a, members: fleet.members, isOrgOwner: true), ["owner_id": "u-grace", "team": "Platform"])
        XCTAssertEqual(edit.changes(from: a, members: fleet.members, isOrgOwner: false), ["team": "Platform"])
        edit.owner = "Riley "
        XCTAssertEqual(edit.changes(from: a, members: fleet.members, isOrgOwner: true)["owner_name"], "Riley")

        // Assign owner: someone without an account, then a member; each goes in the audit log.
        let named = await store.assignOwner("ag-mac-codex", to: "Riley")
        XCTAssertTrue(named)
        XCTAssertEqual(store.detail?.agent.owner?.login, "Riley")
        XCTAssertEqual(store.detail?.agent.owner?.id, "", "no account")
        XCTAssertEqual(store.detail.map { AgentEdit($0.agent).owner }, "Riley")
        await store.assignOwner("ag-mac-codex", to: "u-linus")
        XCTAssertEqual(store.detail?.agent.owner?.login, "linus")
        await store.loadAudit()
        let assigned = store.audit?.records.filter { $0.event == "agent.owner_assigned" }.map(\.detail) ?? []
        XCTAssertEqual(Array(assigned.prefix(2)), ["owner linus", "owner Riley"])
    }

    @MainActor
    func testSuspendingClaimingDecidingAndPolicies() async throws {
        let fleet = FleetStore(api: API(backend: DemoBackend(speed: 50)), toasts: ToastCenter(), defaults: UserDefaults(suiteName: "cp-\(UUID())")!)
        let store = ControlStore(fleet: fleet)

        // An agent nobody owns gets one.
        await store.claim("ag-mac-codex")
        XCTAssertEqual(store.detail?.agent.owner?.login, "ada")

        // Suspending one Sidefleet can't stop says so, and cancels its pending approval.
        await store.loadAgent("ag-triage")
        XCTAssertEqual(store.detail?.agent.pendingApprovals, 1)
        let incident = await store.suspend("ag-triage", reason: "Leaked a ticket", revokeCredentials: true, cancelRunning: true)
        XCTAssertEqual(incident?.cancelledApprovals, 1)
        XCTAssertEqual(store.detail?.agent.status, "suspended")
        XCTAssertEqual(store.detail?.agent.credentials, [], "its key is revoked")
        XCTAssertTrue(store.detail?.permissions.allSatisfy { $0.decision == "deny" } ?? false)
        XCTAssertEqual(store.detail?.incidents.first?.reason, "Leaked a ticket")
        await store.reactivate("ag-triage")
        XCTAssertEqual(store.detail?.agent.status, "idle")
        XCTAssertNotNil(store.detail?.incidents.first?.reactivatedAt)

        // Deciding moves an approval to resolved.
        await store.loadApprovals()
        let held = try XCTUnwrap(store.pending?.approvals.first)
        XCTAssertEqual(held.shortDigest, "sha256:7f3a…c91e")
        await store.decide(held, approve: true)
        XCTAssertEqual(store.pending?.pending, 0)
        XCTAssertEqual(store.resolved?.approvals.first { $0.id == held.id }?.statusLabel.label, "Approved")
        XCTAssertEqual(held.taskID, "demo-ledger", "the card links to its task")
        XCTAssertEqual(held.choices.count, 4, "the thread's four choices")
        let decided = try XCTUnwrap(store.resolved?.approvals.first { $0.id == held.id })
        XCTAssertEqual(decided.how, "Approved once")
        XCTAssertTrue(decided.command.contains("ledger_entries"), "the command that was decided")

        // Policies: a toggle, a new one, the evaluator.
        await store.loadPolicies()
        let web = try XCTUnwrap(store.policies?.first { $0.name == "Web access" })
        await store.setActive(web, false)
        XCTAssertEqual(store.policies?.first { $0.id == web.id }?.active, false)
        var draft = PolicyDraft()
        draft.name = "No egress for Payments"
        draft.scope = "team"
        draft.appliesTo = "Payments"
        draft.tools = "net.fetch"
        draft.decision = "deny"
        draft.priority = 30
        let saved = await store.save(nil, draft)
        XCTAssertEqual(saved?.scope, "team")
        await store.evaluate(agent: nil, tool: "shell.exec", action: "git push origin main")
        XCTAssertEqual(store.evaluation?.decided.label, "Denied")
        XCTAssertEqual(store.evaluation?.policy?.name, "Push to protected branches")

        // Registering shows the key once, and everything above is in the audit log.
        var a = NewAgent()
        a.name = "nightly-reports"
        let ok = await store.register(a)
        XCTAssertTrue(ok)
        XCTAssertTrue(store.freshKey?.key.hasPrefix("sfk_") ?? false)
        await store.loadAudit()
        let events = store.audit?.records.map(\.event) ?? []
        for e in ["agent.owner_assigned", "agent.suspended", "agent.reactivated", "approval.approved", "policy.deactivated", "policy.created", "agent.registered"] {
            XCTAssertTrue(events.contains(e), "\(e) in \(events)")
        }
        let csv = await store.export(format: "csv")
        XCTAssertTrue(String(decoding: csv ?? Data(), as: UTF8.self).hasPrefix("seq,at,actor"))
    }

    func testAModeAnswerWithAndWithoutEntitlements() throws {
        let base: [String: JSONValue] = ["mode": "watch", "chosen": true, "edited": [], "decisions": 3, "pending_approvals": 0]
        let old: ControlMode = try decode(.object(base))
        XCTAssertNil(old.plan)
        XCTAssertNil(old.entitlements, "an older control plane says nothing, which means everything")
        var gated = base
        gated["plan"] = "free"
        gated["entitlements"] = ["enforcement": false, "custom_policies": false, "audit_export": false]
        let m: ControlMode = try decode(.object(gated))
        XCTAssertEqual(m.plan, "free")
        XCTAssertEqual(m.entitlements, Entitlements(enforcement: false, customPolicies: false, auditExport: false))
        gated["entitlements"] = ["enforcement": true, "custom_policies": true, "audit_export": true]
        XCTAssertEqual(try decode(.object(gated), ControlMode.self).entitlements, .all)
    }

    func testWhichModesAreLocked() {
        let none = Entitlements(enforcement: false, customPolicies: false, auditExport: false)
        XCTAssertEqual(Entitlements.all.lockedModes(current: .off), [])
        XCTAssertEqual(none.lockedModes(current: .off), [.balanced, .strict])
        XCTAssertEqual(none.lockedModes(current: .watch), [.balanced, .strict])
        XCTAssertEqual(none.lockedModes(current: .balanced), [.strict], "the level the org is in is never locked")
        XCTAssertEqual(none.lockedModes(current: .strict), [.balanced])
        XCTAssertTrue(none.leavingForGood(from: .balanced, to: .watch))
        XCTAssertTrue(none.leavingForGood(from: .strict, to: .off))
        XCTAssertFalse(none.leavingForGood(from: .balanced, to: .balanced))
        XCTAssertFalse(none.leavingForGood(from: .watch, to: .off), "nothing to lose")
        XCTAssertFalse(Entitlements.all.leavingForGood(from: .balanced, to: .watch))
        XCTAssertEqual(Entitlements.leaveQuestion(to: .watch).title, "Switch to Watch only?")
    }

    @MainActor
    func testTheDemoCanShowAnOrgWithoutGovernance() async throws {
        let backend = DemoBackend(speed: 50)
        let fleet = FleetStore(api: API(backend: backend), toasts: ToastCenter(), defaults: UserDefaults(suiteName: "cp-\(UUID())")!)
        let store = ControlStore(fleet: fleet)
        await fleet.refresh()
        XCTAssertEqual(store.entitlements, .all)
        XCTAssertEqual(store.lockedModes, [])
        await backend.setEntitled(false)
        await fleet.refresh()
        XCTAssertEqual(fleet.enforcement, .balanced)
        XCTAssertEqual(store.lockedModes, [.strict])
        XCTAssertFalse(store.entitlements.customPolicies)
        await store.setMode(.strict)
        XCTAssertEqual(fleet.enforcement, .balanced, "refused: the plan doesn't include it")
        XCTAssertEqual(fleet.toasts.toasts.last?.title, "Could not change the safety level")
        let csv = await store.export(format: "csv")
        XCTAssertNil(csv)
        await store.setMode(.watch)
        XCTAssertEqual(store.lockedModes, [.balanced, .strict])
        await backend.setEntitled(true)
        await fleet.refresh()
        XCTAssertEqual(store.lockedModes, [])
    }
}
