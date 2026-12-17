import Foundation
import XCTest
@testable import SidefleetKit

/// Agents whose sign-in expired: what the machine, the bell and the thread say, who may sign
/// them in from the app, and the sign-in itself against the demo.
final class SignInTests: XCTestCase {
    private func decode<T: Decodable>(_ v: JSONValue, _ t: T.Type = T.self) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(v))
    }

    private func worker(_ id: String, owner: JSONValue = .null, mine: Bool = true, canSignIn: Bool = true, signedOut: [String] = [], agents: [String] = ["claude"]) throws -> Worker {
        var a: [String: JSONValue] = [:]
        for name in agents { a[name] = ["version": "1"] }
        return try decode([
            "id": .string(id), "display_name": .string(id.capitalized), "owner": owner, "mine": .bool(mine),
            "capabilities": [
                "agents": .object(a), "can_sign_in": .bool(canSignIn),
                "signed_out": .array(signedOut.map { ["agent": .string($0), "since": "2026-11-29T10:00:00Z", "message": "Failed to authenticate"] }),
            ],
        ])
    }

    func testAMachineSaysWhichAgentsAreSignedOut() throws {
        let w = try worker("studio", signedOut: ["claude"], agents: ["claude", "codex"])
        XCTAssertTrue(w.isSignedOut(.claude))
        XCTAssertFalse(w.canRun(.claude))
        XCTAssertTrue(w.canRun(.codex))
        XCTAssertEqual(w.capabilities.signedOut.first?.message, "Failed to authenticate")
        XCTAssertTrue(w.capabilities.canSignIn)
        let old: Worker = try decode(["id": "old", "capabilities": ["agents": ["claude": ["version": "1"]]]])
        XCTAssertTrue(old.canRun(.claude), "an older control plane says nothing: signed in")
        XCTAssertFalse(old.capabilities.canSignIn)
    }

    func testTheWordsNameTheMachineAndTheCommand() {
        let t = SignInTarget(workerID: "studio", machine: "Studio", agent: .claude)
        XCTAssertEqual(SignInRules.banner(t), "Claude Code on Studio is signed out. Run `claude auth login` on Studio, then it picks tasks up again.")
        XCTAssertEqual(SignInRules.button(t), "Sign in to Claude Code on Studio")
        XCTAssertEqual(SignInRules.manual(t), "Or run `claude auth login` on Studio")
        XCTAssertEqual(SignInRules.command(.codex), "codex login")
        XCTAssertEqual(SignInRules.done(t, resumed: 1), "Claude Code on Studio is signed in again · 1 task resumed")
        XCTAssertEqual(SignInRules.done(t, resumed: 3), "Claude Code on Studio is signed in again · 3 tasks resumed")
    }

    func testOnlyAnAgentSignedOutEverywhereIsOffBounds() throws {
        let a = try worker("a", signedOut: ["claude"])
        let b = try worker("b")
        XCTAssertFalse(SignInRules.signedOutEverywhere(.claude, in: [a, b]), "b can still take it")
        XCTAssertTrue(SignInRules.signedOutEverywhere(.claude, in: [a]))
        XCTAssertFalse(SignInRules.signedOutEverywhere(.codex, in: [a]), "nobody has it: not the same thing")
        XCTAssertEqual(SignInRules.targets(in: [a, b]).map(\.id), ["a/claude"])
    }

    func testOnlyTheMachinesOwnerSignsItIn() throws {
        let mine = try worker("mine", owner: ["id": "u1", "login": "me"], mine: true)
        let theirs = try worker("theirs", owner: ["id": "u2", "login": "them"], mine: false)
        let nobodys = try worker("shared")
        let old = try worker("old", canSignIn: false)
        XCTAssertTrue(SignInRules.canStart(mine, agent: .claude, isOrgOwner: false))
        XCTAssertFalse(SignInRules.canStart(theirs, agent: .claude, isOrgOwner: true), "not even an org owner signs in someone else's machine")
        XCTAssertTrue(SignInRules.canStart(nobodys, agent: .claude, isOrgOwner: true))
        XCTAssertFalse(SignInRules.canStart(nobodys, agent: .claude, isOrgOwner: false))
        XCTAssertFalse(SignInRules.canStart(mine, agent: .opencode, isOrgOwner: true), "opencode asks for a provider first")
        XCTAssertTrue(SignInRules.canStart(mine, agent: .antigravity, isOrgOwner: false), "agy prints a Google link and asks for the code")
        XCTAssertEqual(SignInRules.command(.antigravity), "agy acp --login")
        XCTAssertFalse(SignInRules.canStart(old, agent: .claude, isOrgOwner: true), "too old to")
        XCTAssertFalse(SignInRules.canStart(nil, agent: .claude, isOrgOwner: true))
    }

    func testTheBellItemCarriesWhereToSignIn() throws {
        let i: InboxItem = try decode([
            "id": "t1", "reason": "signed_out", "label": "Waiting: its agent is signed out", "detail": "Claude Code on Studio is signed out.",
            "sign_in": ["worker_id": "studio", "machine": "Studio", "agent": "claude"],
        ])
        XCTAssertEqual(i.signIn, SignInTarget(workerID: "studio", machine: "Studio", agent: .claude))
        let plain: InboxItem = try decode(["id": "t2", "reason": "failed"])
        XCTAssertNil(plain.signIn)
        XCTAssertFalse(plain.isMachine)
        // Signed out before any task ran into it: about the machine, so it opens Machines.
        let machine: InboxItem = try decode([
            "id": "m1", "kind": "machine", "reason": "signed_out", "label": "Waiting: its agent is signed out",
            "sign_in": ["worker_id": "studio", "machine": "Studio", "agent": "claude"],
        ])
        XCTAssertTrue(machine.isMachine)
    }

    func testTheThreadShowsWhyItWentBackInTheQueue() throws {
        var o: [String: JSONValue] = ["id": "r1", "task": "t", "status": "running", "worker_id": "studio", "created_at": "2026-11-07T07:00:00Z"]
        o["agent"] = "claude"
        var t = Turn(run: try decode(.object(o), Run.self))
        t.apply(RunEvent(runID: "r1", seq: 0, kind: "status", payload: [
            "status": "queued", "reason": "signed out", "agent": "claude", "worker_id": "studio", "machine": "Studio",
            "message": "Failed to authenticate", "elsewhere": false, "note": "Claude Code is signed out on Studio. It waits.",
        ], at: Date()))
        guard case .signedOut(let n)? = t.groups.last else { return XCTFail("a signed-out notice: \(t.groups)") }
        XCTAssertEqual(n.target, SignInTarget(workerID: "studio", machine: "Studio", agent: .claude))
        XCTAssertEqual(n.note, "Claude Code is signed out on Studio. It waits.")
        XCTAssertFalse(n.elsewhere)
        XCTAssertEqual(t.activity, "queued")
        XCTAssertNil(t.machine, "it no longer runs there")
    }

    /// The server forgets the session a signed-out agent reported, so replaying the old events must not bring it back.
    func testGoingBackInTheQueueDropsTheSession() throws {
        for reason in ["signed out", "usage limit"] {
            var t = Turn(run: try decode(["id": "r1", "task": "t", "agent": "claude", "status": "stopped", "created_at": "2026-11-07T07:00:00Z"], Run.self))
            t.apply(RunEvent(runID: "r1", seq: 0, kind: "agent_init", payload: ["session_id": "dead"], at: Date()))
            XCTAssertEqual(t.run.sessionID, "dead")
            t.apply(RunEvent(runID: "r1", seq: 1, kind: "status", payload: ["status": "queued", "reason": .string(reason)], at: Date()))
            XCTAssertNil(t.run.sessionID, reason)
        }
    }

    func testASessionKeepsItsFields() throws {
        let s: SignInSession = try decode(["id": "s1", "agent": "codex", "machine": "Studio", "worker_id": "studio", "state": "link", "link": "https://x.example/device", "user_code": "WXYZ-12345"])
        XCTAssertEqual(s.userCode, "WXYZ-12345")
        XCTAssertEqual(s.manual, "codex login", "the manual way, when the control plane doesn't say")
        XCTAssertFalse(s.finished)
    }

    /// The demo machine's Claude Code is signed out with a task waiting; signing in from the app
    /// opens the link, sends the code and resumes the task.
    @MainActor
    func testSigningInFromTheAppAgainstTheDemo() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let workers = try await api.workers()
        let vps = try XCTUnwrap(workers.first { $0.id == "hetzner-vps" })
        XCTAssertTrue(vps.isSignedOut(.claude))
        XCTAssertFalse(SignInRules.signedOutEverywhere(.claude, in: workers), "the Mac mini still runs Claude Code")
        let inbox = try DemoData.inbox(now: Date()).map { try decode($0, InboxItem.self) }
        let waiting = try XCTUnwrap(inbox.first { $0.reason == "signed_out" })
        XCTAssertEqual(waiting.signIn?.workerID, "hetzner-vps")
        let before = try await api.run("demo-signin")
        XCTAssertEqual(before.status, .queued)

        var opened: [URL] = []
        let model = SignInModel(target: SignInTarget(worker: vps, agent: .claude), api: api, pollEvery: .milliseconds(20)) { opened.append($0) }
        model.start()
        try await until { model.state == "needs_code" }
        XCTAssertEqual(opened.count, 1, "the link opens once")
        XCTAssertEqual(model.link?.host, "claude.ai")
        XCTAssertFalse(model.canSend)
        model.code = "the-code"
        XCTAssertTrue(model.canSend)
        await model.send()
        try await until { model.finished }
        XCTAssertEqual(model.state, "done")
        XCTAssertEqual(model.headline, "Claude Code on Hetzner VPS is signed in again · 1 task resumed")
        XCTAssertNil(model.link, "nothing sensitive is kept once it's over")
        XCTAssertEqual(model.code, "")
        let after = try await api.workers()
        XCTAssertFalse(after.first { $0.id == "hetzner-vps" }?.isSignedOut(.claude) ?? true)
        let resumed = try await api.run("demo-signin")
        XCTAssertEqual(resumed.status, .running, "the task that waited starts")
    }

    @MainActor
    private func until(_ check: @MainActor () -> Bool) async throws {
        for _ in 0..<300 {
            if check() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("timed out")
    }
}
