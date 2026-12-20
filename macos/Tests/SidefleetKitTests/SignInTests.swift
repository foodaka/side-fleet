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
        XCTAssertEqual(SignInRules.banner(t), "Claude Code on Studio is signed out, so Studio takes no Claude Code tasks until it’s signed in again.")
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

    // MARK: Claude Code's one-year sign-in

    func testAMachineSaysWhetherItKeepsAOneYearSignIn() throws {
        let w: Worker = try decode([
            "id": "studio", "display_name": "Studio", "mine": true,
            "capabilities": [
                "agents": ["claude": ["version": "1"]], "can_sign_in": true, "can_keep_signed_in": true,
                "claude_token": ["saved_at": "2026-12-20T09:15:00Z", "by": "sam", "removable": true],
            ],
        ])
        XCTAssertTrue(w.capabilities.canKeepSignedIn)
        let token = try XCTUnwrap(w.capabilities.claudeToken)
        XCTAssertEqual(token.by, "sam")
        XCTAssertTrue(token.removable)
        XCTAssertNotNil(token.savedAt)
        let old = try worker("old")
        XCTAssertFalse(old.capabilities.canKeepSignedIn, "an older machine says nothing: it can't")
        XCTAssertNil(old.capabilities.claudeToken)
    }

    func testOnlyAMachineThatCanKeepATokenOffersOne() throws {
        let keeps: Worker = try decode(["id": "a", "mine": true, "owner": ["id": "u1", "login": "me"], "capabilities": ["agents": ["claude": ["version": "1"]], "can_sign_in": true, "can_keep_signed_in": true]])
        let noClaude: Worker = try decode(["id": "b", "mine": true, "capabilities": ["agents": ["codex": ["version": "1"]], "can_sign_in": true, "can_keep_signed_in": true]])
        let theirs: Worker = try decode(["id": "c", "mine": false, "owner": ["id": "u2", "login": "them"], "capabilities": ["agents": ["claude": ["version": "1"]], "can_sign_in": true, "can_keep_signed_in": true]])
        XCTAssertTrue(SignInRules.canKeep(keeps, isOrgOwner: false))
        XCTAssertFalse(SignInRules.canKeep(try worker("old"), isOrgOwner: true), "its Sidefleet can't keep one")
        XCTAssertFalse(SignInRules.canKeep(noClaude, isOrgOwner: true), "no Claude Code there")
        XCTAssertFalse(SignInRules.canKeep(theirs, isOrgOwner: true), "someone else's machine")
        XCTAssertFalse(SignInRules.canKeep(nil, isOrgOwner: true))
    }

    func testTheOneYearSignInSaysWhatItDoes() throws {
        let t = SignInTarget(workerID: "studio", machine: "Studio", agent: .claude, mode: .longLived)
        XCTAssertEqual(t.id, "studio/claude/long_lived")
        XCTAssertEqual(SignInTarget(workerID: "studio", machine: "Studio", agent: .claude).id, "studio/claude", "the regular sign-in keeps its id")
        XCTAssertEqual(SignInRules.title(t), "Keep Claude Code signed in on Studio")
        XCTAssertEqual(SignInRules.intro(t, token: nil), "Sign in once, and Studio gets a token that keeps Claude Code signed in for a year, with no sign-in to renew in between.")
        XCTAssertEqual(SignInRules.keepPoints(t).count, 4)
        XCTAssertTrue(SignInRules.keepPoints(t)[2].contains("doesn’t cancel the token itself"), "removing it is not revoking it")
        XCTAssertEqual(SignInRules.manualText(t), "Or run `claude setup-token` on Studio and add the token to its `worker.env` as `CLAUDE_CODE_OAUTH_TOKEN`")
        XCTAssertEqual(SignInRules.manualCommand(t), "claude setup-token")
        XCTAssertEqual(SignInRules.manualCommand(t.with(.login)), "claude auth login")

        var saved = DateComponents()
        saved.year = 2026
        saved.month = 12
        saved.day = 20
        saved.hour = 12
        let at = try XCTUnwrap(Calendar.current.date(from: saved))
        let ends = try XCTUnwrap(SignInRules.ends(at))
        XCTAssertEqual(Calendar.current.component(.year, from: ends), 2027)
        XCTAssertEqual(Calendar.current.component(.day, from: ends), 20)
        let token = ClaudeToken(savedAt: at, by: "sam", removable: true)
        let row = SignInRules.tokenRow(token)
        XCTAssertEqual(row.title, "Claude Code signed in for a year")
        XCTAssertEqual(row.detail, "by @sam · until \(SignInRules.longDate(ends))")
        XCTAssertTrue(SignInRules.tokenRow(ClaudeToken(removable: false)).title.contains("set outside Sidefleet"))
        XCTAssertEqual(SignInRules.replaces(t, token: token), "It replaces the one-year sign-in Studio has now, saved on \(SignInRules.longDate(at)).")

        let remove = t.with(.signOut)
        XCTAssertEqual(SignInRules.title(remove), "Remove the one-year sign-in from Studio?")
        XCTAssertEqual(SignInRules.intro(remove, token: token), "Claude Code on Studio stops using the token saved by @sam on \(SignInRules.longDate(at)).")
        XCTAssertTrue(SignInRules.removePoints(remove, token: token)[1].hasSuffix("stays valid until about \(SignInRules.longDate(ends))."))
        XCTAssertTrue(SignInRules.removePoints(remove, token: nil)[1].hasSuffix("stays valid until it expires."))
        XCTAssertEqual(SignInRules.tokenStopped("Studio"), "The one-year sign-in Claude Code uses on Studio stopped working, so Studio takes no Claude Code tasks. Sign in again and it picks them up.")
    }

    func testASessionSaysItsModeAndWhatWasLeft() throws {
        let s: SignInSession = try decode(["id": "s1", "agent": "claude", "machine": "Studio", "worker_id": "studio", "state": "done", "mode": "sign_out", "signed_in": false])
        XCTAssertEqual(s.mode, .signOut)
        XCTAssertEqual(s.signedIn, false)
        let year: SignInSession = try decode(["id": "s2", "agent": "claude", "mode": "long_lived"])
        XCTAssertEqual(year.manual, "claude setup-token")
        XCTAssertNil(year.signedIn)
        let old: SignInSession = try decode(["id": "s3", "agent": "claude", "mode": "something-new"])
        XCTAssertEqual(old.mode, .login, "a mode it doesn't know reads as the regular sign-in")
    }

    /// The VPS's Claude Code is signed out; giving it a one-year sign-in waits for the go-ahead,
    /// then runs like the regular one and leaves a token on the machine; removing the Mac mini's
    /// leaves Claude Code on its own sign-in.
    @MainActor
    func testAOneYearSignInAndRemovingOneAgainstTheDemo() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let workers = try await api.workers()
        let vps = try XCTUnwrap(workers.first { $0.id == "hetzner-vps" })
        XCTAssertTrue(SignInRules.canKeep(vps, isOrgOwner: true))
        XCTAssertNil(vps.capabilities.claudeToken)

        var opened: [URL] = []
        let model = SignInModel(target: SignInTarget(worker: vps, agent: .claude, mode: .longLived), api: api, pollEvery: .milliseconds(20)) { opened.append($0) }
        XCTAssertTrue(model.awaitingGoAhead, "it says what it does first")
        XCTAssertEqual(model.state, "asking")
        model.begin()
        XCTAssertFalse(model.awaitingGoAhead)
        try await until { model.state == "needs_code" }
        XCTAssertEqual(opened.count, 1)
        model.code = "the-code"
        await model.send()
        try await until { model.finished }
        XCTAssertEqual(model.state, "done")
        let lasts = try XCTUnwrap(SignInRules.ends(model.doneAt))
        XCTAssertEqual(model.headline, "Claude Code on Hetzner VPS stays signed in until about \(SignInRules.longDate(lasts)) · 1 task resumed")
        let after = try await api.workers()
        let saved = try XCTUnwrap(after.first { $0.id == "hetzner-vps" }?.capabilities.claudeToken)
        XCTAssertEqual(saved.by, "ada")
        XCTAssertTrue(saved.removable)
        XCTAssertFalse(after.first { $0.id == "hetzner-vps" }?.isSignedOut(.claude) ?? true)

        let mini = try XCTUnwrap(after.first { $0.id == "mac-mini" })
        let had = try XCTUnwrap(mini.capabilities.claudeToken)
        let remove = SignInModel(target: SignInTarget(worker: mini, agent: .claude, mode: .signOut), api: api, token: had, pollEvery: .milliseconds(20)) { _ in }
        XCTAssertTrue(remove.awaitingGoAhead)
        remove.begin()
        XCTAssertEqual(remove.headline, "Removing it from Mac mini…")
        try await until { remove.finished }
        XCTAssertEqual(remove.headline, "Removed. Claude Code on Mac mini uses its own sign-in now.")
        XCTAssertFalse(remove.signedOutAfter)
        XCTAssertEqual(remove.token, had, "what it said about the token stays as it was")
        let gone = try await api.workers()
        XCTAssertNil(gone.first { $0.id == "mac-mini" }?.capabilities.claudeToken)
    }

    @MainActor
    func testTheRegularSignInSaysItTakesTheOneYearSignInOff() throws {
        let api = API(backend: DemoBackend(speed: 50))
        let t = SignInTarget(workerID: "mac-mini", machine: "Mac mini", agent: .claude)
        let m = SignInModel(target: t, api: api, token: ClaudeToken(removable: true)) { _ in }
        XCTAssertFalse(m.awaitingGoAhead, "the regular sign-in needs no go-ahead")
        XCTAssertEqual(m.replacingNote, "Once you’re signed in, the one-year sign-in is taken off Mac mini, and Claude Code uses this sign-in instead.")
        XCTAssertNil(SignInModel(target: t, api: api, token: ClaudeToken(removable: false)) { _ in }.replacingNote, "one set outside Sidefleet stays")
        XCTAssertNil(SignInModel(target: t, api: api) { _ in }.replacingNote)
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
